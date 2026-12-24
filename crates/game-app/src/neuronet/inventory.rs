//! The NeuroNet inventory and the commodity and equipment dealers
//! (`nn_inventory.cpp`, `nn_dealer.cpp`; the factory classes "NN_Inventory"
//! and "NN_Dealer"). A dealer is an inventory window in dealer mode
//! (`NN_Dealer : NN_Inventory`) that sits next to the player's inventory
//! (its `+0x974`, which points back through its own `+0x360`); both are
//! [`NnInventory`] here, the dealer with [`NnInventory::dealer_mode`] set.
//!
//! The base's dealer character opens them ([`open_dealer`],
//! `NnInventoryOpenDealer`): the inventory under the NeuroNet bar's
//! inventory button, the dealer next to it, both bound and opened; the
//! bar's open animation then places the button at the panel's origin and
//! shows the inventory ([`open_window`]; the dealer's re-open through the
//! bar is D1135's, [`panel_opened`] standing in for it).
//!
//! The register's row D1148 tells how the port came to its present state and
//! what it does another way.

use std::rc::Rc;

use neuron_client::text::rdl::{RdlNode, RenderDisplayList, append_text_maybe_markup, load_ids};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, WireButtonInit, create_button_control, create_edit_control,
    create_rich_text_win, create_static_control, create_text_control, create_toggle_button_control,
    create_ui_scroll, create_wire_button_control, create_wire_static_control,
};
use neuron_client::ui::control::{WinControl, base, find_child};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::controls::wire::{WireWidget, join_column};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::immediate::{capability, primitive, render_state};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::services::{HoverKey, ToolTipHover};
use neuron_client::ui::tree::{
    ACTIVE, DrawHost, MeshPass, NodeId, Payload, Property, Ui, VISIBLE, Widget,
};
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::num::trunc_to_i32;

use super::arrival_text::{char_upper, format_strings, ids_text};
use super::cargo_bar::{self, CargoBarInit};
use super::equip_stats;
use super::market::{MarketView, StockedGood};
use super::repair::format_grouped_number;
use super::ship_hardpoints::ShipHardpoints;
use super::ship_view::{self, ShipViewControl, ShipViewInit};
use crate::base::market as client_market;

/// The inventory's factory class and window name.
pub const INVENTORY: &[u8] = b"NN_Inventory";
const INVENTORY_CLASS: &str = "NN_Inventory";
/// The dealer's factory class and window name.
pub const DEALER: &[u8] = b"NN_Dealer";
const DEALER_CLASS: &str = "NN_Dealer";

/// The NeuroNet bar's inventory panel (`NnPanelSlot(0x66)`).
pub const PANEL_ID: i32 = 0x66;
/// The panel's origin next to a dealer (`NnInventoryOpenDealer`'s
/// `NnMainButtonSetPanelOrigin`).
pub const DEALER_PANEL_ORIGIN: Vector = Vector::new(
    f32::from_bits(0xbf23_d70a),
    f32::from_bits(0x3ea8_f5c3),
    f32::from_bits(0xbfa4_dd2f),
);

/// The rows on a page.
pub const ROWS: usize = 5;

/// The info card's text style.
const CARD_STYLE: u16 = 0x9ca4;
/// The stat pane's header style and text (`ShowInfoCard`'s second pane).
const STATS_HEADER_STYLE: u16 = 0xf64;
const STATS_HEADER_IDS: u32 = 0x6e1;
const SELECT_SOUND: &[u8] = b"ui_select_item";
const ITEM_SOUND: &[u8] = b"ui_item_select";
const FILTER_SOUND: &[u8] = b"ui_filter_select";
/// The UI sound slot of an item put into the cargo bay.
const BAY_SOUND: u32 = 0x10;
/// `Archetype::AClassEngine`.
const ENGINE_CLASS: u32 = 0xc;
const PLACEHOLDER_MESH: &[u8] = b"equipment\\models\\weapons\\li_rad_launcher.cmp";
const GREEN_SQUARE: &[u8] = b"Interface\\NeuroNet\\Inventory\\INV_green_square.3db";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";
/// `G_NnPaletteArgb_679bac`.
const PALETTE_ARGB: u32 = 0xff1d_bf3b;
/// `G_HudChromeColorRgba` read as a dword.
const HUD_CHROME: u32 = u32::from_le_bytes([0x87, 0xc3, 0xe0, 0xc0]);
/// `G_NnGoodDealIcons`.
const GOOD_DEAL_ICONS: [&[u8]; 6] = [
    b"Interface\\NeuroNet\\Inventory\\INV_green_circle.3db",
    b"Interface\\NeuroNet\\Inventory\\INV_red_circle.3db",
    b"Interface\\NeuroNet\\Inventory\\INV_yellow_circle.3db",
    b"Interface\\NeuroNet\\Inventory\\INV_green_square.3db",
    b"Interface\\NeuroNet\\Inventory\\INV_red_square.3db",
    b"Interface\\NeuroNet\\Inventory\\INV_yellow_square.3db",
];
/// The credits line's prefix ("CREDITS $").
const IDS_CREDITS: i32 = 0x476;
/// `G_NnTextScratchCapacity`.
const SCRATCH_CHARS: usize = 0x1000;
/// The game option of the HUD (`kGameOptHud`).
const GAME_OPT_HUD: u32 = 10;

/// A dealer's purchase (`NN_Inventory::BuyFromDealer`) for the client to
/// make: the selected market good, its archetype, the count asked and its
/// package price (`GetMarketPackagePrice`), where it goes and the good's
/// ammunition package.
#[derive(Clone, Debug, PartialEq)]
pub struct DealerBuy {
    pub good_id: u32,
    pub arch_id: u32,
    pub count: i32,
    pub package_price: i32,
    pub placement: BuyPlacement,
    /// The equipment dealer's voice line (`NnVoiceEnqueue`): "mounted" or
    /// "loaded_into_cargo_hold"; none at the other dealers.
    pub voice: Option<u32>,
    /// A gun mounted on a hardpoint whose projectile needs no ammunition:
    /// the hardpoint joins weapon group 0 (`G_WeaponGroups.AddHardpoint`).
    pub weapon_group: bool,
    /// The good's ammunition package (`FreeAmmoArchId`, `FreeAmmoCount`).
    pub ammo: Option<AmmoPackage>,
}

/// The client's requests compare whole; the package's sizes are never
/// NaN (they come from the game data's volumes).
impl Eq for DealerBuy {}

/// Where a purchase goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BuyPlacement {
    /// The hold (`ReqAddPlayerCargobaseline`: the bay, the count, not
    /// mounted).
    #[default]
    Hold,
    /// One onto the partner's hint hardpoint (`+0x394`,
    /// `ReqAddPlayerItemOnHardpointbaseline`: mounted); it takes no hold
    /// space.
    Hardpoint(Vec<u8>),
    /// One into the bay mounted (`ReqAddPlayerMountedCargobaseline`): a
    /// single cargo-bay item with nothing of its class equipped.
    MountedCargo,
}

/// What `NN_Inventory::ToggleEquip` asks of the client: the items moved
/// (sent whole with the player's list, `ReqPlayerEquipmentbaseline`, or
/// each through the server, `ReqModifyPlayerEquipbaseline`), the voice
/// line and the weapon group's change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EquipChange {
    /// Applied to the player's list, which is then sent
    /// (`ReqPlayerEquipmentbaseline`, docked only).
    pub loadout: Vec<ItemChange>,
    /// The ids of the window's list in its order (`Ship.Loadout`, sorted by
    /// `SortFrom`), in which the list is sent (PT305).
    pub order: Vec<u16>,
    /// Each sent (`ReqModifyItem`) and applied to the player's list.
    pub modify: Vec<ItemChange>,
    /// `NnVoiceEnqueue(id, 0)`.
    pub voice: Option<u32>,
    pub weapon_group: Option<GroupChange>,
    /// The ids of the window's list in its order (`Ship.Loadout`), which
    /// the Gf ship takes for a model built again
    /// (`GfShip->SetEquipment(&Ship.Loadout)`, `RebuildModel()`); empty for
    /// no rebuild of the window's own.
    pub gf_ship: Vec<u16>,
}

/// An item's new place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemChange {
    pub id: u16,
    /// The hardpoint, `None` for the cargo bay.
    pub hardpoint: Option<Vec<u8>>,
    pub equipped: bool,
}

/// A change of `G_WeaponGroups` (then sent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupChange {
    /// `AddHardpoint(0, name)`.
    Add(Vec<u8>),
    /// `RemoveHardpoint(name)`.
    Remove(Vec<u8>),
}

/// A good's ammunition package as `BuyFromDealer` reads it at the click.
#[derive(Clone, Debug, PartialEq)]
pub struct AmmoPackage {
    /// `FreeAmmoArchId` and its good (`Arch2Good`).
    pub arch_id: u32,
    pub good_id: u32,
    /// `FreeAmmoCount`.
    pub count: i32,
    /// The ammunition's `Volume`, `None` when it has no equipment (the
    /// package count stands and nothing is asked of the market).
    pub volume: Option<f32>,
    /// The purchase's own `Volume` (0 when it does not go into the hold).
    pub gun_volume: f32,
    /// `GetPlayerShipHoldSizebaseline()` and the player's list's
    /// `get_cargo_space_occupied()`.
    pub hold_size: f32,
    pub cargo_used: f32,
    /// `MAX_PLAYER_AMMO` less the ammunition carried
    /// (`find_matching_cargo(ammo, 0, 1.0f)`).
    pub room: i32,
}

/// A sale of the player's selected item (`NN_Inventory::SellSelected`) for
/// the client to make: the good, the item, the count (capped by the
/// item's) and the cash it fetches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DealerSell {
    pub good_id: u32,
    pub item_id: u16,
    pub count: i32,
    pub cash: i32,
}

/// `NnDealer::BuyShip`'s purchase for the client to make: the package's
/// good, the partner's list (the new ship's), this window's hull and the
/// cost the dealer worked out.
#[derive(Clone, Debug, PartialEq)]
pub struct ShipPurchase {
    /// `+0x97c`, the package's good.
    pub good_id: u32,
    /// The partner's `Ship.Loadout`, as the server's records.
    pub loadout: Vec<game_sim::protocol::records::EquipRecord>,
    /// This window's `Ship.ShipArchId`.
    pub ship_arch_id: u32,
    /// The package's price less the trade-in, less what the market pays
    /// for this window's loadout, plus what it pays for the partner's.
    pub cost: i32,
}

// The client's requests compare whole; the healths are never NaN (the
// server's records hold a health in 0 ..= 1).
impl Eq for ShipPurchase {}

/// A window's row as the server's record: the hardpoint's name with its
/// terminator, empty in the cargo bay. The request's records carry no
/// mission flag (`RpcEquipHandleFromList` leaves `Field_0x0f` 0).
#[must_use]
pub fn loadout_record(row: &LoadoutRow) -> game_sim::protocol::records::EquipRecord {
    game_sim::protocol::records::EquipRecord {
        count: row.count,
        health: row.health,
        arch_id: row.view.arch_id,
        id: row.id,
        equipped: u8::from(row.equipped),
        field_0f: 0,
        hardpoint: row.hardpoint.as_ref().map_or_else(Vec::new, |h| {
            let mut v = h.clone();
            v.push(0);
            v
        }),
    }
}

/// `BuyShip`'s server calls at `base` for a player with `credits` and
/// collision `groups`: `ClientMarketRequestBuy(base, good, 1)`, the groups
/// at full health (`ReqPlayerCollisionGroupsbaseline`), the cash less the
/// cost (`ReqPlayerCashbaseline`), the new list
/// (`ReqPlayerEquipmentbaseline`), the hull (`ReqPlayerShipArchbaseline`)
/// and its health 1 (`ReqPlayerHullStatusbaseline`).
#[must_use]
pub fn ship_purchase_messages(
    purchase: &ShipPurchase,
    base: u32,
    credits: i32,
    groups: &[game_sim::protocol::records::CollisionGroup],
) -> Vec<game_sim::protocol::ClientMessage> {
    use game_sim::protocol::ClientMessage;
    use game_sim::protocol::to_server::{
        ReqCollisionGroups, ReqEquipment, ReqHullStatus, ReqSetCash, ReqShipArch,
    };
    let groups = groups
        .iter()
        .map(|g| game_sim::protocol::records::CollisionGroup {
            id: g.id,
            health: 1.0,
        })
        .collect();
    vec![
        client_market::buy_request(base, purchase.good_id, 1),
        ClientMessage::ReqCollisionGroups(ReqCollisionGroups { groups }),
        ClientMessage::ReqSetCash(ReqSetCash {
            value: credits.wrapping_sub(purchase.cost),
        }),
        ClientMessage::ReqEquipment(ReqEquipment {
            records: purchase.loadout.clone(),
        }),
        ClientMessage::ReqShipArch(ReqShipArch {
            value: purchase.ship_arch_id,
        }),
        ClientMessage::ReqHullStatus(ReqHullStatus { value: 1.0 }),
    ]
}

/// `SellSelected`'s market and server calls for `sell` at `base`: with the
/// good on the market, its stock raised by the count; then the cash
/// gained (`ReqPlayerGainCashbaseline`), `ClientMarketRequestSell` and the
/// item's count removed (`ReqRemovePlayerEquipbaseline`, whose local
/// removal is the client's). Nothing for a good not on the market.
pub fn sell_messages(
    market: &mut client_market::ClientMarket,
    base: u32,
    sell: &DealerSell,
) -> Vec<game_sim::protocol::ClientMessage> {
    use game_sim::protocol::ClientMessage;
    use game_sim::protocol::to_server::{ReqChangeCash, ReqRemoveItem};
    let Some(entry) = market.get_mut(&sell.good_id) else {
        return Vec::new();
    };
    entry.stock += sell.count;
    vec![
        ClientMessage::ReqChangeCash(ReqChangeCash { value: sell.cash }),
        client_market::sell_request(base, sell.good_id, sell.count),
        ClientMessage::ReqRemoveItem(ReqRemoveItem {
            equip_id: u32::from(sell.item_id),
            count: sell.count,
        }),
    ]
}

/// `BuyFromDealer`'s market and server calls for `buy` at `base`: with
/// the good in stock, the count capped by the stock (an unsigned compare)
/// and the stock lowered; then `ClientMarketRequestBuy`, the good added
/// where [`BuyPlacement`] says (full health) and the package price paid
/// (`ReqPlayerSpendCashbaseline`, the amount negated); then the
/// ammunition package: as much of the ammunition's stock as the package
/// holds bought from the market, of which what fits the hold (with the
/// purchase's volume taken first) and the ammunition limit goes into the
/// hold. Nothing for a good not in stock.
pub fn buy_messages(
    market: &mut client_market::ClientMarket,
    base: u32,
    buy: &DealerBuy,
) -> Vec<game_sim::protocol::ClientMessage> {
    use game_sim::protocol::ClientMessage;
    use game_sim::protocol::to_server::{ReqAddItem, ReqChangeCash};
    let Some(entry) = market.get_mut(&buy.good_id).filter(|e| e.stock > 0) else {
        return Vec::new();
    };
    let mut count = buy.count;
    if entry.stock.cast_unsigned() < count.cast_unsigned() {
        count = entry.stock;
    }
    entry.stock -= count;
    let add = |arch_id: u32, count: i32, mounted: u8, hardpoint: &[u8]| {
        let mut hardpoint = hardpoint.to_vec();
        hardpoint.push(0);
        ClientMessage::ReqAddItem(ReqAddItem {
            arch_id,
            count,
            health: 1.0,
            mounted,
            hardpoint,
        })
    };
    let mut messages = vec![client_market::buy_request(base, buy.good_id, count)];
    messages.push(match &buy.placement {
        BuyPlacement::Hold => add(buy.arch_id, count, 0, b"BAY"),
        BuyPlacement::Hardpoint(name) => add(buy.arch_id, 1, 1, name),
        BuyPlacement::MountedCargo => add(buy.arch_id, 1, 1, b"BAY"),
    });
    messages.push(ClientMessage::ReqChangeCash(ReqChangeCash {
        value: buy.package_price.wrapping_mul(count).wrapping_neg(),
    }));
    if let Some(ammo) = &buy.ammo {
        let mut bought = ammo.count;
        if ammo.volume.is_some() {
            match market.get_mut(&ammo.good_id).filter(|e| e.stock > 0) {
                Some(entry) => {
                    if entry.stock < bought {
                        bought = entry.stock;
                    }
                    entry.stock -= bought;
                    messages.push(client_market::buy_request(base, ammo.good_id, bought));
                }
                None => bought = 0,
            }
        }
        let gun_volume = if buy.placement == BuyPlacement::Hold {
            ammo.gun_volume
        } else {
            0.0
        };
        let free = f64::from(ammo.hold_size)
            - f64::from(ammo.cargo_used)
            - f64::from(count.cast_unsigned()) * f64::from(gun_volume);
        let mut take = bought;
        if let Some(volume) = ammo.volume.filter(|&v| f64::from(v) != 0.0) {
            take = trunc_to_i32(free / f64::from(volume)).min(bought);
        }
        take = take.min(ammo.room);
        if take > 0 {
            messages.push(add(ammo.arch_id, take, 0, b"BAY"));
        }
    }
    messages
}

/// `FInventoryShipModel::PlayMountSound`'s slot for an equipment class
/// (`get_class_type`), none for the others.
#[must_use]
pub fn mount_sound_slot(class_type: u32) -> Option<u32> {
    match class_type {
        0x6 | 0xa | 0x14 | 0x15 | 0x16 | 0x19 | 0x1c => Some(0x16),
        0xb | 0xd | 0xe => Some(0x15),
        0xc | 0xf => Some(0x13),
        0x11 | 0x13 | 0x21 => Some(0x12),
        0x12 | 0x1e | 0x1f | 0x20 => Some(0x14),
        _ => None,
    }
}

/// What the windows read of the client's state (the reference's globals).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InventoryInput {
    /// The market of the base the player is docked at
    /// (`GetClientLocationCurrentBase`, `GetClientLocationBaseMarket`);
    /// `None` out of a base.
    pub market: Option<Rc<MarketView>>,
    /// `GetPlayerCredits`.
    pub credits: i32,
    /// `GetPlayerShipArchetypeId`.
    pub ship_arch_id: u32,
    /// `G_NnInventoryLastMode`: the player's own inventory's last filter,
    /// 0 until that window opens.
    pub last_mode: i32,
    /// `GetClientCurrentBaseStridName`, 0 for none.
    pub base_name_ids: i32,
    /// `NnDealer::GetBaseFactionFeeling`.
    pub base_feeling: f32,
    /// The reputation group of the player's base, which that is about.
    pub base_group: Option<u32>,
    /// `GetPlayerRankLevel`.
    pub rank_level: i32,
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// `MAX_PLAYER_AMMO`.
    pub max_player_ammo: i32,
    /// `GetPlayerShipHoldSizebaseline()`: the ship archetype's hold size,
    /// 0 without one.
    pub hold_size: f32,
    /// The player's list's `get_cargo_space_occupied()`.
    pub cargo_used: f32,
    /// The ship archetype's nanobot and shield battery limits
    /// (`Archetype::Ship +0x140`, `+0x144`), `None` without one.
    pub packed_limits: Option<(i32, i32)>,
    /// Of each archetype the player's list carries, the count of its
    /// `find_matching_cargo(arch, 0, 1.0f)` item, never a mission's.
    pub carried: std::collections::BTreeMap<u32, i32>,
    /// The player's list (`GetPlayerEquipDescListbaseline`), in its order,
    /// with what the rows read of each item.
    pub loadout: Vec<LoadoutRow>,
    /// The views of the launchers' projectiles (`find_by_archetype`,
    /// `GetEquipment`), for the missing-ammunition rows.
    pub ammo_views: std::collections::BTreeMap<u32, StockedGood>,
    /// The ship view's model of the player's ship (`LoadShip`).
    /// `NnShipResaleValue(player ship, true)`: the player's ship's trade-in
    /// value at the docked base (its good's price times the mean health of
    /// its collision groups and the hull's health, times 0.8), 0 without.
    pub ship_trade_in: i32,
    pub ship_model: Rc<super::ship_hardpoints::ShipModel>,
    /// The player's ship's destroyed collision groups
    /// (`GetPlayerCollisionGroupList` on `GetPlayerShipArchetype`), which
    /// the view shows when `LoadShip`'s flag is set.
    pub ship_damage: Rc<crate::ship_damage::ShipDamage>,
    /// The ship archetype and the collision groups' revision
    /// (`GetPlayerCollisionRevision`) `ship_damage` was made from.
    pub ship_damage_key: (u32, u32),
}

/// An item of the player's list as the inventory's rows read it.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadoutRow {
    /// `EquipDesc::Id`.
    pub id: u16,
    /// The archetype's view (`GetEquipment`, `find_by_archetype`,
    /// `NnItemFilterMode`).
    pub view: StockedGood,
    pub count: i32,
    pub health: f32,
    pub equipped: bool,
    /// `bMission`: a mission gave the item.
    pub mission: bool,
    /// `NnListHasLauncherFor(list, arch)`: a launcher of the list fires it.
    pub has_launcher: bool,
    /// The projectile archetype of a gun, mine dropper or countermeasure
    /// dropper (`ProjectileArchetype`), when it names one.
    pub ammo: Option<u32>,
    /// `Hardpoint`, `None` for an item in the cargo bay (`is_internal`).
    pub hardpoint: Option<Vec<u8>>,
    /// `Owner`: the ship model that loaded the item (`LoadShip`), which it
    /// keeps when it goes over to the other window's.
    pub owner: RowOwner,
}

/// Whose ship model loaded an item (`EquipDesc::Owner`, the model's
/// address in the reference): the inventory's or the dealer's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowOwner {
    /// None yet: the player's list as the server gives it.
    #[default]
    None,
    Inventory,
    Dealer,
}

/// `FEquipVisualSet::AttachAll`'s hardpoints: those of the list's external
/// items whose good has an attachment model (`Attach` loads it; the
/// model's load is taken to succeed, D1143).
/// `EquipDescList::find_matching_cargo(arch, 0, 1.0f)` over a window's
/// list, a mission's items left out: a combinable good's first item;
/// otherwise the unmounted item whose health is closest to 1 (the first of equal ones; the difference
/// is compared unrounded with the best so far, which starts at 2 and is
/// stored as a float).
fn find_matching_cargo(rows: &[LoadoutRow], arch: u32) -> Option<&LoadoutRow> {
    let combinable = rows
        .iter()
        .find(|r| r.view.arch_id == arch)
        .and_then(|r| r.view.arch_good.as_ref())
        .is_some_and(|g| g.combinable);
    if combinable {
        return rows
            .iter()
            .find(|r| r.view.arch_id == arch && !r.mission && r.count >= 0);
    }
    let mut best = None;
    let mut best_diff = 2.0f32;
    for r in rows {
        if r.view.arch_id != arch || r.mission || r.equipped {
            continue;
        }
        let diff = 1.0 - f64::from(r.health);
        if diff < f64::from(best_diff) {
            #[allow(clippy::cast_possible_truncation)]
            {
                best_diff = diff as f32;
            }
            best = Some(r);
        }
    }
    best
}

/// The count of [`find_matching_cargo`]'s item, 0 without one.
fn carried_count(rows: &[LoadoutRow], arch: u32) -> i32 {
    find_matching_cargo(rows, arch).map_or(0, |r| r.count)
}

/// `EquipDescList::get_cargo_space_occupied` over a window's list: each
/// cargo-bay item's count times its archetype's volume, added to a float
/// total stored after each item.
fn cargo_occupied(rows: &[LoadoutRow]) -> f32 {
    let mut total = 0.0f32;
    for r in rows {
        #[allow(clippy::cast_possible_truncation)]
        {
            total = (cargo_occupied_by(r) + f64::from(total)) as f32;
        }
    }
    total
}

/// `EquipDesc::get_cargo_space_occupied`: the count times the volume of an
/// item in the cargo bay, 0 for a mounted one.
fn cargo_occupied_by(row: &LoadoutRow) -> f64 {
    if row.hardpoint.is_some() || row.view.arch_id == 0 {
        return 0.0;
    }
    let volume = row.view.equipment.as_ref().map_or(0.0, |e| e.volume);
    f64::from(row.count) * f64::from(volume)
}

/// The hold bar's lengths in the full bar's frame (`NN_Inventory::Draw`,
/// `nn_inventory.cpp:2282`): the end of the used part, and with an item
/// under the mouse or a dealer's offer the end of what stays of it (or of
/// it without the offer), which is where the selected bar begins.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct HoldBar {
    split: Option<f32>,
    used: f32,
}

/// The bar of a hold with `capacity` and `used`; `item` is the hold the
/// item under the mouse or chosen takes of it, `offer` what the dealer's
/// good would take. A hold without a capacity counts as full.
#[allow(clippy::cast_possible_truncation)]
fn hold_bar(half_x: f32, capacity: f32, used: f32, item: i32, offer: i32) -> HoldBar {
    let (mut fill, mut offered, mut free) = (0.0f32, 0.0f32, 0.0f64);
    if capacity > 0.0 {
        let inverse = f64::from(1.0 / capacity);
        free = (f64::from(capacity) - f64::from(used)) * inverse;
        fill = (f64::from(item) * inverse) as f32;
        offered = (f64::from(offer) * inverse) as f32;
    }
    let width = f64::from(half_x + half_x);
    let right = (f64::from(half_x) - width * free) as f32;
    if item > 0 {
        // At least 0.025 of the bar.
        let fill = fill.max(0.025);
        HoldBar {
            split: Some((f64::from(right) - width * f64::from(fill)) as f32),
            used: right,
        }
    } else if offer > 0 {
        HoldBar {
            split: Some(right),
            used: (width * f64::from(offered) + f64::from(right)) as f32,
        }
    } else {
        HoldBar {
            split: None,
            used: right,
        }
    }
}

/// `NnInventoryDrawBarQuad` with the render states around it: black at
/// alpha 0x0a from the left end to `x` in the frame of `bar`, at z 0.001,
/// the depth test always passing and the depth written; the depth function
/// is less-equal after it.
fn bar_mask(ui: &Ui, host: &mut dyn DrawHost, bar: NodeId, x: f32, half: Vector) {
    let (Some(node), Some(control)) = (ui.node(bar), ui.win_control(bar)) else {
        return;
    };
    let (o, p) = (control.offset, node.position);
    let at = v(o.x + p.x, o.y + p.y, o.z + p.z);
    let Some(imm) = host.immediate() else {
        return;
    };
    imm.set_render_state(render_state::ZENABLE, 1);
    imm.set_render_state(render_state::ZFUNC, 8);
    imm.set_render_state(render_state::ZWRITEENABLE, 1);
    imm.bind_modelview(&Transform::new(node.orientation, at));
    imm.disable(capability::TEXTURE_2D);
    imm.enable(capability::BLEND);
    imm.set_blend_func(2, 4);
    imm.color4ubv([0, 0, 0, 0x0a]);
    imm.begin(primitive::QUADS);
    imm.vertex(x, half.y, 0.001);
    imm.vertex(x, -half.y, 0.001);
    imm.vertex(-half.x, -half.y, 0.001);
    imm.vertex(-half.x, half.y, 0.001);
    imm.end();
    imm.set_render_state(render_state::ZFUNC, 4);
}

/// `RenderInstance(camera, instance, 1.0, 0)` of a bar's mesh.
fn submit_bar(ui: &Ui, host: &mut dyn DrawHost, bar: NodeId) {
    if let Some(mesh) = ui.win_control(bar).and_then(|c| c.mesh.as_deref()) {
        host.submit_mesh(mesh, MeshPass::Render { flags: 0 });
    }
}

/// `NnListHasLauncherFor(list, ammo)`: a gun, mine dropper or
/// countermeasure dropper of the list fires `ammo`.
fn has_launcher_for(rows: &[LoadoutRow], ammo: u32) -> bool {
    rows.iter().any(|r| r.ammo == Some(ammo))
}

/// `EquipDescVector::add_equipment_item(desc, combinable)` on a window's
/// rows: a combinable good folds into the first row of its archetype
/// (the counts added and the healths joined as the list does), anything
/// else is appended. A combinable row whose first match differs in its
/// mission flag, owner or hardpoint, where the reference never returns, is
/// appended.
fn add_equipment_row(rows: &mut Vec<LoadoutRow>, row: LoadoutRow) {
    let combinable = row.view.arch_good.as_ref().is_some_and(|g| g.combinable);
    if combinable
        && let Some(found) = rows.iter_mut().find(|r| r.view.arch_id == row.view.arch_id)
        && found.mission == row.mission
        && found.owner == row.owner
        && found.hardpoint.as_deref().map(<[u8]>::to_ascii_lowercase)
            == row.hardpoint.as_deref().map(<[u8]>::to_ascii_lowercase)
    {
        if found.health >= 1.0 || found.health.is_nan() {
            found.count = found.count.wrapping_add(row.count);
            found.health = row.health;
        } else if row.health >= 1.0 || row.health.is_nan() {
            found.count = found.count.wrapping_add(row.count);
        } else {
            let sum = f64::from(found.health) + f64::from(row.health);
            let total = row.count.wrapping_add(found.count);
            if sum >= 1.0 {
                found.count = total;
                found.health = (sum - 1.0) as f32;
            } else {
                found.health = sum as f32;
                found.count = total.wrapping_sub(1);
            }
        }
        return;
    }
    rows.push(row);
}

/// The list's items as `FEquipVisualSet::AttachAll` reads them: each
/// archetype and its hardpoint (`None` in the cargo bay).
pub(crate) fn equipment_items(loadout: &[LoadoutRow]) -> Vec<(u32, Option<Vec<u8>>)> {
    loadout
        .iter()
        .map(|row| (row.view.arch_id, row.hardpoint.clone()))
        .collect()
}

fn attached_hardpoints(loadout: &[LoadoutRow]) -> impl Iterator<Item = &[u8]> {
    loadout.iter().filter_map(|row| {
        let attaches = row
            .view
            .arch_good
            .as_ref()
            .is_some_and(|g| g.visual_attachment);
        row.hardpoint.as_deref().filter(|_| attaches)
    })
}

impl InventoryInput {
    fn docked(&self) -> bool {
        self.market.is_some()
    }
}

/// The texts `ShowInfoCard` reads of an archetype: in ship mode
/// (`+0x4e0`) the ship's (`Archetype::GetShip`: `IdsName`, `IdsInfo1`,
/// `IdsInfo2`, `IdsInfo3`, `IdsInfo`), otherwise the good's
/// (`find_by_archetype`: `IdsName`, `IdsInfo`), else the equipment's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InfoCardTexts {
    pub ids_name: i32,
    pub ids_first: i32,
    pub ids_second: i32,
    /// The ship's `IdsInfo2` and `IdsInfo3` (a dealer's panes).
    pub ship_panes: [i32; 2],
    /// A ship archetype in ship mode.
    pub ship: bool,
    /// An item's stat lines (`BuildDealerEquipmentStatText`), which the
    /// item mode shows.
    pub stats: super::equip_stats::EquipStats,
    /// A good without a hp type's trade report
    /// (`AppendCommodityTradeReport`: its price at each known base, best
    /// first), which a dealer's item mode shows in place of the stats.
    pub trade_report: Option<Vec<Vec<u16>>>,
}

/// The row `RefreshItemList` found selected (`FirstSelected`,
/// `SelectedHpClass`): an empty hardpoint's class, or an archetype.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardChoice {
    HpClass(i32),
    Arch(u32),
}

/// `G_NnHpClassInfoIds`: an empty hardpoint's card by its class.
const HP_CLASS_INFO_IDS: [u32; 10] = [
    0x38b, 0x38c, 0x394, 0x38f, 0x38d, 0x38e, 0x390, 0x391, 0x392, 0x393,
];

/// What `Slot45` makes with the player's ship and out of a base.
#[derive(Default)]
struct ShipControls {
    empty: Option<NodeId>,
    full: Option<NodeId>,
    selected: Option<NodeId>,
    label: Option<NodeId>,
    title: Option<NodeId>,
    quantity: [Option<NodeId>; 8],
}

/// `FillItemRow`'s arguments after the count (`HpClass` is never read).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowArgs {
    pub price: i32,
    pub health: i32,
    pub show_toggle: bool,
    pub equipped: bool,
    pub mission: bool,
    pub usable: bool,
    pub empty_ids: i32,
    pub always_show_count: bool,
}

/// One row's controls (`+0x3e8..+0x49c`, by name).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Row {
    pub name: Option<NodeId>,
    pub view: Option<NodeId>,
    pub price: Option<NodeId>,
    pub quantity: Option<NodeId>,
    pub button: Option<NodeId>,
    pub mesh: Option<NodeId>,
    pub good_deal: Option<NodeId>,
    pub mission_text: Option<NodeId>,
    pub damage: Option<NodeId>,
    pub toggle: Option<NodeId>,
}

/// The dealer's transfer panel (`+0x364..+0x37c`, the quantity `+0x9d0`),
/// which the open copies to the partner inventory.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transfer {
    pub button: Option<NodeId>,
    pub view: Option<NodeId>,
    pub mesh: Option<NodeId>,
    pub name: Option<NodeId>,
    pub damage: Option<NodeId>,
    pub price: Option<NodeId>,
    pub good_deal: Option<NodeId>,
}

impl Transfer {
    fn complete(&self) -> bool {
        self.mesh.is_some()
            && self.name.is_some()
            && self.damage.is_some()
            && self.price.is_some()
            && self.good_deal.is_some()
    }
}

/// The dealer's own controls (`+0x994..+0x9f0`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DealerControls {
    pub welcome_text: Option<NodeId>,
    pub welcome_line: Option<NodeId>,
    pub welcome_help: Option<NodeId>,
    pub buy_text: Option<NodeId>,
    pub buy_arrow: Option<NodeId>,
    pub sell_text: Option<NodeId>,
    pub sell_arrow: Option<NodeId>,
    pub buy_sell_trade_button: Option<NodeId>,
    pub quantity_prompt: Option<NodeId>,
    pub quantity_slider: Option<NodeId>,
    pub quantity_text: Option<NodeId>,
    pub quantity_price: Option<NodeId>,
    pub quantity_total: Option<NodeId>,
    pub quantity_total_text: Option<NodeId>,
    pub quantity_edit: Option<NodeId>,
    pub transfer_quantity: Option<NodeId>,
    pub error_help: Option<NodeId>,
    pub plus_minus: Option<NodeId>,
    pub transfer_price_text: Option<NodeId>,
    /// The ship dealer's (trade mode 2): `ContinueButton`, `ContinueText`,
    /// `ShipBuyProblem`, `BackToShipDealer` (with a ship of the player's)
    /// and `ShipDealerShipPrice`.
    pub continue_button: Option<NodeId>,
    pub continue_text: Option<NodeId>,
    pub ship_buy_problem: Option<NodeId>,
    pub back_to_ship_dealer: Option<NodeId>,
    pub ship_price: Option<NodeId>,
}

/// The window (`NN_Inventory`, and `NN_Dealer` in dealer mode).
#[derive(Debug, Default)]
pub struct NnInventory {
    pub control: WinControl,
    /// The selected row the last list refresh found.
    pub card_choice: Option<CardChoice>,
    /// The archetypes' card texts the client gave, by archetype and ship
    /// mode, and those asked for.
    pub card_texts: std::collections::BTreeMap<(u32, bool), InfoCardTexts>,
    card_asked: std::collections::BTreeSet<(u32, bool)>,
    /// The card the window waits to show: its texts were asked afresh when
    /// the card's archetype changed to it.
    card_pending: Option<(u32, bool)>,
    /// The window's own node, which its card requests name (set by its
    /// update).
    own_id: Option<NodeId>,
    /// What the window reads; set by its owner after the factory made it.
    pub input: InventoryInput,
    /// `+0x3a8`: the ids of the player's list as the open (property 0x48)
    /// saved it, whose items sell at the used-goods rate.
    pub saved_ids: Vec<u16>,
    /// `+0x35c`: an `NN_Dealer`.
    pub dealer_mode: bool,
    /// `+0x360`: the inventory's dealer.
    pub dealer: Option<NodeId>,
    /// `NN_Dealer +0x974`: the dealer's inventory.
    pub inventory: Option<NodeId>,
    /// `NN_Dealer +0x978`: 1 commodities, 2 ships, 3 equipment.
    pub trade_mode: i32,
    /// `+0x32c`: the filter (0 weapons, 1 ammo, 2 equipment, 3 the hold,
    /// 4 commodities).
    pub mode: i32,
    /// `+0x3c4`.
    pub first_row: i32,
    /// `+0x3c8`: the row count the list last had.
    pub row_count: i32,
    /// `+0x3a4`.
    pub selected_index: i32,
    /// `+0x3cc`.
    pub hover_index: i32,
    /// `+0x4e7`.
    pub need_bind: bool,
    pub rows: [Row; ROWS],
    pub inventory_scroll: Option<NodeId>,
    pub player_cash: Option<NodeId>,
    pub player_title: Option<NodeId>,
    pub close_button: Option<NodeId>,
    /// `+0x970` / `+0x96c`: the own window's trade-route button and label.
    pub trade_route_button: Option<NodeId>,
    pub trade_route_text: Option<NodeId>,
    /// Slot 46: the window never offers a trade route (`NN_Scanner`'s).
    pub no_trade_route: bool,
    pub filter_weapons: Option<NodeId>,
    pub filter_cargo_bay: Option<NodeId>,
    pub filter_equipment: Option<NodeId>,
    pub filter_commodity: Option<NodeId>,
    pub filter_ammo: Option<NodeId>,
    pub info_card_info: Option<NodeId>,
    pub info_card_view: Option<NodeId>,
    /// `+0x398..+0x3a0`: the dealer's three panes.
    pub info_card_facts: Option<NodeId>,
    pub info_card_stats: Option<NodeId>,
    pub info_card_values: Option<NodeId>,
    pub jettison_button: Option<NodeId>,
    /// `FInventoryShipModel::ShipView` (`ShipView_Control`).
    pub ship_view: Option<NodeId>,
    /// Its `InfoText` (`ShipView_Info`, "View Ship Infocard").
    pub ship_info_button: Option<NodeId>,
    /// `+0x948`: the item the equip toggle moved, whose row the next list
    /// refresh keeps selected and in view.
    pub focus_item: Option<u16>,
    /// That row, as the last fill of the list counted it (`FocusCounter`).
    focus_row: Option<i32>,
    /// `+0x394`: the hardpoint the partner dealer's selected good would go
    /// on (`FindHardpointForGood(good, 0)`), `None` for the empty string.
    pub hint_hardpoint: Option<Vec<u8>>,
    /// `FInventoryShipModel::ShipArchId`.
    pub ship_arch_id: u32,
    /// `FInventoryShipModel::Loadout` (`+0x1c`): the list `LoadShip` and
    /// `SortFrom` keep, in display order ([`NnInventory::sort_from`]).
    pub ship_loadout: Vec<LoadoutRow>,
    pub transfer: Transfer,
    pub dealer_controls: DealerControls,
    /// `+0x388`, `+0x38c`, `+0x390`: the selected entry's price, count and
    /// archetype.
    pub transfer_price: i32,
    pub transfer_count: i32,
    pub transfer_arch: u32,
    /// `+0x4cc`, `+0x4d0`, `+0x4d4`: the hold's empty, full and selected
    /// bars; `+0x4dc` their label (with the player's ship).
    pub cargo_bars: [Option<NodeId>; 3],
    pub cargo_label: Option<NodeId>,
    /// `+0x944`: the own window's info-card title (with the player's ship).
    pub info_card_title: Option<NodeId>,
    /// `+0x4b8`: `InfoCard_Name`.
    pub info_card_name: Option<NodeId>,
    /// `+0x91c..+0x938`: the jettison panel (out of a base).
    pub quantity_controls: [Option<NodeId>; 8],
    /// `+0x93c`, `+0x940`.
    pub field_93c: i32,
    pub field_940: i32,
    /// `+0x4e1`.
    pub field_4e1: bool,
    /// `+0x4e0`: the card shows the ship.
    pub field_4e0: bool,
    pub field_4e2: bool,
    /// `+0x4e4`, `+0x4e5`: opened.
    pub field_4e4: bool,
    pub result_4e5: bool,
    pub field_4e6: bool,
    pub field_4e8: i32,
    pub field_4ec: i32,
    pub field_910: i32,
    /// `+0x90c`: the collision groups' revision the view's hull last
    /// showed, `None` for the constructor's -1.
    pub field_90c: Option<u32>,
    /// `+0x914`: the jettison's pause.
    pub field_914: f32,
    /// `+0x3b8`, `+0x3b9`, `+0x3c0`, `+0x3c1`: a trade's flags.
    pub field_3b8: bool,
    pub field_3b9: bool,
    pub field_3c0: bool,
    pub field_3c1: bool,
    /// `+0x3bc`: the good the last purchase from the dealer bought, which
    /// the next list refresh checks (`+0x3b9`) or hands to the dealer's
    /// refit check (`+0x3c0`, then `+0x3c1`).
    pub field_3bc: u32,
    /// `NN_Dealer +0x980`, `+0x984`, `+0x988`, `+0x98c`, `+0x9f4`.
    pub field_980: i32,
    pub field_984: bool,
    pub field_988: i32,
    pub field_98c: bool,
    pub field_9f4: bool,
    /// `NN_Dealer +0x990`.
    pub base_feeling: f32,
    /// `NN_Dealer +0x97c`: the ship package shown (`ShowShipPackage`).
    pub field_97c: u32,
    /// `NN_Dealer +0x9f8`: the package's hull's price at the base, truncated.
    pub field_9f8: i32,
    /// `NN_Dealer +0x9fc`: the player's ship's trade-in value at the base
    /// (`RestorePlayerShipView`'s `NnShipResaleValue`), 0 until then.
    pub field_9fc: i32,
    /// The shown package's hull: its model, hold size and nanobot and
    /// shield battery limits (`Archetype::GetShip`'s, read by the client).
    pub package: Option<PackageHull>,
}

/// The ship dealer's package hull as the windows read it.
#[derive(Clone, Debug, PartialEq)]
pub struct PackageHull {
    pub model: Rc<super::ship_hardpoints::ShipModel>,
    pub hold_size: f32,
    pub nanobot_limit: i32,
    pub battery_limit: i32,
}

/// `NnLoadoutResaleValue(list, owner, saved)` docked at a base with a
/// market: for each item with a good (of `owner` only, when one is given),
/// a non-commodity, non-combinable good held in `saved` (without a list,
/// any) at the used-goods rate (`ftol(price * 0.3 + 0.499999)`) times its
/// count and health, anything else at its truncated price times its count.
pub fn loadout_resale_value(
    rows: &[LoadoutRow],
    owner: Option<RowOwner>,
    saved: Option<&[u16]>,
    market: &MarketView,
) -> i32 {
    let mut total: i32 = 0;
    for row in rows {
        let Some(good) = row.view.arch_good.as_ref() else {
            continue;
        };
        if owner.is_some_and(|o| o != row.owner) {
            continue;
        }
        let price = client_market::price(&market.market, good.id);
        let held = saved.is_none_or(|s| s.contains(&row.id));
        if row.view.filter_mode != 4 && !good.combinable && held {
            let unit =
                trunc_to_i32(f64::from(price) * 0.300_000_011_920_928_96 + 0.499_998_986_721_038_8);
            total = total.wrapping_add(trunc_to_i32(
                f64::from(row.count) * f64::from(row.health) * f64::from(unit),
            ));
        } else {
            total = total.wrapping_add(trunc_to_i32(f64::from(price)).wrapping_mul(row.count));
        }
    }
    total
}

/// `NnShipResaleValue(ship, true)` with the ship's good's `price` at the
/// docked base: `ftol(ftol(price * mean * hull) * 0.8)`, `mean` the mean
/// health of the collision groups (1 without any) and `hull` the hull's
/// health scale.
#[must_use]
pub fn ship_resale_value(price: f32, hull: f32, group_health: &[f32]) -> i32 {
    let price = trunc_to_i32(f64::from(price));
    let mean = if group_health.is_empty() {
        1.0
    } else {
        let sum: f64 = group_health.iter().map(|&h| f64::from(h)).sum();
        sum / group_health.len() as f64
    };
    let conditioned = trunc_to_i32(f64::from(price) * mean * f64::from(hull));
    trunc_to_i32(f64::from(conditioned) * 0.800_000_011_920_929)
}

/// What the client resolves of a ship package for the ship dealer
/// ([`set_ship_package`]): the package good, its hull's ship archetype with
/// its model, the package's first addon list as rows and the hull's price
/// at the base.
#[derive(Clone, Debug)]
pub struct ShipPackage {
    pub good_id: u32,
    pub ship_arch_id: u32,
    pub model: Rc<super::ship_hardpoints::ShipModel>,
    pub addons: Vec<LoadoutRow>,
    pub hull_price: i32,
    /// The hull's `hold_size`, `nanobot_limit` and `shield_battery_limit`.
    pub hold_size: f32,
    pub nanobot_limit: i32,
    pub battery_limit: i32,
}

fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

fn hide(ui: &mut Ui, id: Option<NodeId>, hidden: bool) {
    prop(ui, id, Property::Hidden(hidden));
}

fn flags_and(ui: &mut Ui, id: Option<NodeId>, mask: u8) {
    if let Some(n) = id.and_then(|i| ui.node_mut(i)) {
        n.flags &= mask;
    }
}

fn flags_or(ui: &mut Ui, id: Option<NodeId>, bits: u8) {
    if let Some(n) = id.and_then(|i| ui.node_mut(i)) {
        n.flags |= bits;
    }
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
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
    tooltip: i32,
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
            ids,
            justification,
            tooltip,
            corner_anchor,
            ..TextInit::default()
        },
    )
}

fn wire(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    position: Vector,
    half: Vector,
    tooltip: i32,
) -> Option<NodeId> {
    create_wire_button_control(
        ui,
        id,
        name,
        &WireButtonInit {
            sound: Some(ITEM_SOUND),
            position,
            half_extents: half,
            tooltip,
            ..WireButtonInit::default()
        },
    )
}

/// `CreateStaticControl` with the arguments 0, 0, 0, then `wire_colour`
/// (no wire render, no colouring, render to window, no clear render) and
/// the force radius.
fn static_control(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    mesh: &[u8],
    position: Vector,
    half: Vector,
    icon: bool,
) -> Option<NodeId> {
    create_static_control(
        ui,
        id,
        name,
        Some(mesh),
        &StaticInit {
            offset: position,
            half_extents: half,
            no_wire_render: true,
            no_coloring: icon,
            render_to_window: icon,
            no_clear_render: true,
            force_radius: if icon { 0x50 } else { 0 },
            ..StaticInit::default()
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn button(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    mesh: &[u8],
    sound: &[u8],
    position: Vector,
    half: Vector,
    tooltip: i32,
) -> Option<NodeId> {
    create_button_control(
        ui,
        id,
        name,
        Some(mesh),
        &ButtonInit {
            sound: Some(sound),
            position,
            half_extents: half,
            action_button: 1,
            tooltip,
            ..ButtonInit::default()
        },
    )
}

fn damage_bar(ui: &mut Ui, id: NodeId, name: &[u8], position: Vector) -> Option<NodeId> {
    cargo_bar::create(
        ui,
        id,
        name,
        b"",
        &CargoBarInit {
            offset: position,
            half_extents: v(0.03, 0.003, 0.0),
            horizontal: true,
            tooltip2_ids: 0x43c,
            color: PALETTE_ARGB,
            highlight_color: PALETTE_ARGB,
            ..CargoBarInit::default()
        },
    )
}

/// The text control idiom after the welcome and error lines: the label's
/// string goes multi-line unless it already is.
fn make_multi_line(ui: &mut Ui, id: Option<NodeId>) {
    if let Some(t) = id.and_then(|i| ui.widget_mut::<TextControlWidget>(i)) {
        t.text.text.set_multi_line(true);
    }
}

/// `a op b` evaluated in double and stored as a float.
fn dsub(a: f32, b: f32) -> f64 {
    f64::from(a) - f64::from(b)
}

/// `_wcsicmp` in the C locale: `A`..`Z` folded to lower case.
fn wcsicmp(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    let fold = |u: u16| {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&u) {
            u + 32
        } else {
            u
        }
    };
    a.iter()
        .copied()
        .map(fold)
        .chain(std::iter::once(0))
        .cmp(b.iter().copied().map(fold).chain(std::iter::once(0)))
}

/// Runs `f` on the window `id` (taken out of its node for the call).
fn with_window<R>(
    ui: &mut Ui,
    id: Option<NodeId>,
    f: impl FnOnce(&mut NnInventory, &mut Ui, NodeId) -> R,
) -> Option<R> {
    let id = id?;
    ui.with_widget(id, None, |w, ui| {
        w.as_any_mut()
            .downcast_mut::<NnInventory>()
            .map(|w| f(w, ui, id))
    })
}

impl NnInventory {
    /// `NN_Dealer::NN_Dealer`: the inventory's constructor, then the
    /// dealer's fields (trade mode 1). The base's feeling comes with the
    /// input; the single player's rank refresh and the multiplayer's
    /// player-stats request are asked once the window has its input
    /// ([`open_dealer`]).
    #[must_use]
    pub fn new_dealer() -> Self {
        Self {
            dealer_mode: true,
            trade_mode: 1,
            field_980: 1,
            field_988: 1,
            field_9f4: true,
            ..Self::new_inventory()
        }
    }

    /// `NN_Inventory::NN_Inventory` (`ResetFields`).
    #[must_use]
    pub fn new_inventory() -> Self {
        Self {
            row_count: -1,
            selected_index: -1,
            hover_index: -1,
            ..Self::default()
        }
    }

    fn catalog_text(ui: &Ui, ids: u32, chars: usize) -> Vec<u16> {
        ids_text(ui.catalogs.as_deref(), ids, chars)
    }

    fn dealer_trade_mode(&self, ui: &Ui) -> Option<i32> {
        self.dealer
            .and_then(|d| ui.widget::<NnInventory>(d))
            .map(|d| d.trade_mode)
    }

    // ---- Slot45: the controls ------------------------------------------

    /// `NN_Inventory::Slot45`: the controls of the inventory next to a
    /// dealer, of the own window and of its jettison panel out of a base.
    #[allow(clippy::too_many_lines)]
    fn create_inventory_controls(&mut self, ui: &mut Ui, id: NodeId) {
        let mut show_filters = true;
        let mut show_commodity = true;
        let mut base = Vector::ZERO;
        let mut filter_base = Vector::ZERO;
        let mut price_column = 0.025_f32;
        let dealer_trade = self.dealer_trade_mode(ui);
        // The player's own inventory window (no dealer, not a dealer).
        let own_window = dealer_trade.is_none() && !self.dealer_mode;
        let has_ship = self.input.ship_arch_id != 0;
        let docked = self.input.docked();
        let mut ship_controls = ShipControls::default();
        let mut close = None;
        if own_window {
            let _ = base::set_mesh(
                ui,
                id,
                &mut self.control,
                b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp",
                b"",
            );
            ui.lend(id, self, |ui| {
                close = create_button_control(
                    ui,
                    id,
                    b"Inventory_Close",
                    Some(b"Interface\\NeuroNet\\Inventory\\x.3db"),
                    &ButtonInit {
                        sound: Some(SELECT_SOUND),
                        position: v(0.401, 0.237, 0.0),
                        half_extents: v(0.02, 0.02, 0.0),
                        action_button: 1,
                        tooltip: 0x409,
                        ..ButtonInit::default()
                    },
                );
            });
            let _ = self.control.half_extents_from_mesh();
            base = v(-0.43, 0.258, 0.0);
            filter_base = v(-0.43, 0.244, 0.0);
        }
        if let Some(trade) = dealer_trade {
            let _ = base::set_mesh(
                ui,
                id,
                &mut self.control,
                b"Interface\\NeuroNet\\Inventory\\INV_biginforcard.cmp",
                b"",
            );
            self.control.half_extents = v(0.66, 0.397, 0.0);
            self.control.hit_offset = v(0.64, -0.398, 0.0);
            if trade == 1 {
                show_filters = false;
                show_commodity = false;
                price_column = 0.0;
            } else if trade == 3 {
                show_commodity = false;
            }
        }
        if self.input.ship_arch_id == 0 && dealer_trade.is_none() {
            show_filters = false;
            show_commodity = false;
        }
        let mut trade_route = (None, None);
        ui.lend(id, self, |ui| {
            if own_window {
                let _ = text(
                    ui,
                    id,
                    b"PlayerTitle",
                    b"PageHeader",
                    v(-0.42, 0.261, 0.0),
                    (0.839, 0.03),
                    0x213f,
                    1,
                    0,
                    true,
                );
            } else {
                let _ = text(
                    ui,
                    id,
                    b"PlayerTitle",
                    b"PageHeader",
                    v(base.x + 0.219, base.y + -0.039, base.z + 0.0),
                    (0.394, 0.03),
                    0x213f,
                    1,
                    0,
                    false,
                );
            }
            let _ = text(
                ui,
                id,
                b"PlayerCash",
                b"SubHeader",
                v(base.x + 0.219, base.y + -0.072, base.z + 0.0),
                (0.394, 0.03),
                0,
                1,
                0,
                false,
            );
            let price_x = price_column + 0.293;
            for row in 0..ROWS {
                let number = row + 1;
                let offset = f64::from(row as u8) * f64::from(-0.068_f32);
                let row_y = offset as f32;
                let button_y = (offset - 0.131) as f32;
                let _ = wire(
                    ui,
                    id,
                    format!("ItemButton{number}").as_bytes(),
                    v(base.x + 0.067, base.y + button_y, base.z + 0.0),
                    v(0.035, 0.0335, 0.0),
                    0,
                );
                let _ = wire(
                    ui,
                    id,
                    format!("ItemView0{number}").as_bytes(),
                    v(base.x + 0.248, base.y + button_y, base.z + 0.0),
                    v(0.138, 0.034, 0.0),
                    0,
                );
                let mesh_offset = dsub(row_y, 0.131);
                let mesh_row_y = mesh_offset as f32;
                let _ = static_control(
                    ui,
                    id,
                    format!("ItemMesh{number}").as_bytes(),
                    PLACEHOLDER_MESH,
                    v(
                        base.x + 0.066_999_994,
                        (f64::from(base.y) + mesh_offset) as f32,
                        base.z,
                    ),
                    v(0.036, 0.041, 0.0),
                    true,
                );
                let _ = text(
                    ui,
                    id,
                    format!("ItemName0{number}").as_bytes(),
                    b"ItemName",
                    v(
                        base.x + 0.256,
                        (dsub(row_y, 0.118) + f64::from(base.y)) as f32,
                        base.z,
                    ),
                    (0.27, 0.04),
                    0,
                    0,
                    0,
                    false,
                );
                let quantity_offset = dsub(row_y, 0.148);
                let quantity_row_y = quantity_offset as f32;
                let _ = text(
                    ui,
                    id,
                    format!("ItemQuantity0{number}").as_bytes(),
                    b"ItemName",
                    v(
                        base.x + 0.171,
                        (quantity_offset + f64::from(base.y)) as f32,
                        base.z,
                    ),
                    (0.1, 0.04),
                    0,
                    0,
                    0xbcf,
                    false,
                );
                let _ = create_toggle_button_control(
                    ui,
                    id,
                    format!("EquipToggle{number}").as_bytes(),
                    Some(b"Interface\\neuronet\\inventory\\unmount.3db"),
                    &ButtonInit {
                        mesh2: Some(b"Interface\\neuronet\\inventory\\mount.3db"),
                        position: v(
                            base.x + 0.047_000_002,
                            (dsub(row_y, 0.11) + f64::from(base.y)) as f32,
                            base.z + 0.001,
                        ),
                        half_extents: v(0.012, 0.012, 0.0),
                        tooltip: 0x426,
                        tooltip2: 0x425,
                        ..ButtonInit::default()
                    },
                );
                let _ = damage_bar(
                    ui,
                    id,
                    format!("ItemDamage{number}").as_bytes(),
                    v(
                        base.x + 0.066_999_994,
                        (dsub(row_y, 0.158) + f64::from(base.y)) as f32,
                        base.z + 0.001,
                    ),
                );
                let _ = text(
                    ui,
                    id,
                    format!("ItemPrice0{number}").as_bytes(),
                    b"ItemName",
                    v(
                        price_x + base.x,
                        (dsub(row_y, 0.152) + f64::from(base.y)) as f32,
                        base.z,
                    ),
                    (0.12, 0.04),
                    0xbd4,
                    2,
                    0xbd4,
                    false,
                );
                if dealer_trade == Some(1) {
                    let _ = static_control(
                        ui,
                        id,
                        format!("ItemGoodDeal0{number}").as_bytes(),
                        GREEN_SQUARE,
                        v(base.x + 0.365, quantity_row_y + base.y, base.z + 0.001),
                        v(0.012, 0.012, 0.0),
                        false,
                    );
                }
                let made = text(
                    ui,
                    id,
                    format!("CargoMissionText{number}").as_bytes(),
                    b"ItemName",
                    v(base.x + 0.183, mesh_row_y + base.y, base.z),
                    (0.17, 0.04),
                    0,
                    2,
                    0,
                    true,
                );
                if let Some(w) = ui.widget_mut::<NnInventory>(id) {
                    w.rows[row].mission_text = made;
                }
            }
            if own_window {
                let _ = create_rich_text_win(
                    ui,
                    id,
                    b"InfoCard_Info",
                    0.36,
                    0.31,
                    v(0.027, 0.151, 0.0),
                    true,
                );
            }
            let _ = create_ui_scroll(
                ui,
                id,
                b"Inventory_Scroll",
                v(base.x + 0.3989, base.y - 0.099, base.z),
                0.019,
                0.335,
                0,
                5,
                5,
                false,
            );
            let half = v(0.017, 0.017, 0.0);
            if show_filters {
                let y = filter_base.y - 0.463;
                for (name, mesh, x, tooltip) in [
                    (
                        &b"Filter_Weapons"[..],
                        &b"Interface\\NeuroNet\\Inventory\\weaponsicon.3db"[..],
                        0.226_f32,
                        0x2135,
                    ),
                    (
                        b"Filter_Ammo",
                        b"Interface\\NeuroNet\\Inventory\\ammo.3db",
                        0.26,
                        0x214a,
                    ),
                    (
                        b"Filter_Equipment",
                        b"Interface\\NeuroNet\\Inventory\\equipmenticon.3db",
                        0.294,
                        0x2142,
                    ),
                    (
                        b"Filter_CargoBay",
                        b"Interface\\NeuroNet\\Inventory\\cargobay.3db",
                        0.33,
                        0x2141,
                    ),
                ] {
                    let _ = button(
                        ui,
                        id,
                        name,
                        mesh,
                        FILTER_SOUND,
                        v(filter_base.x + x, y, filter_base.z),
                        half,
                        tooltip,
                    );
                }
            }
            if show_commodity {
                let _ = button(
                    ui,
                    id,
                    b"Filter_Commodity",
                    b"Interface\\NeuroNet\\Inventory\\commodities.3db",
                    FILTER_SOUND,
                    v(filter_base.x + 0.364, filter_base.y - 0.463, filter_base.z),
                    half,
                    0x2138,
                );
            }
            if own_window {
                trade_route.0 = create_wire_button_control(
                    ui,
                    id,
                    b"TradeRouteButton",
                    &WireButtonInit {
                        sound: Some(ITEM_SOUND),
                        position: v(base.x + 0.641, base.y - 0.455, base.z),
                        half_extents: v(0.146, 0.026, 0.0),
                        tooltip: 0x3d4,
                        ..WireButtonInit::default()
                    },
                );
                trade_route.1 = text(
                    ui,
                    id,
                    b"TradeRouteText",
                    b"ButtonText",
                    v(base.x + 0.54, base.y - 0.433, base.z),
                    (0.201, 0.06),
                    0x3dc,
                    1,
                    0,
                    true,
                );
            }
            // The hold's bars and their label, with the player's ship.
            if has_ship {
                let bar = v(filter_base.x + 0.0984, filter_base.y - 0.453, filter_base.z);
                ship_controls.full = static_control(
                    ui,
                    id,
                    b"Full_Cargobar",
                    b"Interface\\NeuroNet\\Inventory\\cargofull.3db",
                    bar,
                    v(0.06, 0.014, 0.0),
                    false,
                );
                if let Some(c) = ship_controls.full.and_then(|f| ui.win_control_mut(f)) {
                    c.tooltip_ids = 0x43b;
                }
                ship_controls.empty = static_control(
                    ui,
                    id,
                    b"Empty_Cargobar",
                    b"Interface\\NeuroNet\\Inventory\\cargoempty.3db",
                    bar,
                    Vector::ZERO,
                    false,
                );
                prop(ui, ship_controls.empty, Property::Hidden(true));
                ship_controls.selected = static_control(
                    ui,
                    id,
                    b"SelectedCargobar",
                    b"Interface\\NeuroNet\\Inventory\\cargoselected.3db",
                    bar,
                    Vector::ZERO,
                    false,
                );
                prop(ui, ship_controls.selected, Property::Hidden(true));
                ship_controls.label = text(
                    ui,
                    id,
                    b"CargoLabel",
                    b"Normal",
                    v(filter_base.x + 0.166, filter_base.y - 0.489, filter_base.z),
                    (0.26, 0.06),
                    0x43b,
                    0,
                    0,
                    false,
                );
            }
            let view = ship_view::create_ship_view_control(
                ui,
                id,
                b"ShipView_Control",
                &ShipViewInit {
                    rot_speed: [0.0; 3],
                    offset: [base.x + 0.25, base.y - 0.245, base.z],
                    ypr: [0.0; 3],
                    view_size: [0.13, -0.147, 0.0],
                    show_rect: false,
                    show_wire: false,
                    rect_color: HUD_CHROME,
                    wire_color: 0xffff_ffff,
                },
            );
            flags_and(ui, view, 0xfc);
            // With the player's ship: the own window's info-card title, or
            // a partner dealer's ship-view info button outside trade mode 1.
            if has_ship {
                if own_window {
                    ship_controls.title = text(
                        ui,
                        id,
                        b"Infocard_Title",
                        b"SubHeader",
                        v(0.027, 0.202, 0.0),
                        (0.364, 0.016),
                        0x387,
                        1,
                        0,
                        true,
                    );
                } else if dealer_trade.is_some_and(|t| t != 1) {
                    let _ = button(
                        ui,
                        id,
                        b"ShipView_Info",
                        b"Interface\\NeuroNet\\Inventory\\question.3db",
                        b"ui_open_infocard",
                        v(0.478, -0.424, 0.388),
                        v(0.012, 0.012, 0.0),
                        0xbc4,
                    );
                }
            }
            // Out of a base: the jettison button and its quantity panel.
            if !docked {
                let _ = button(
                    ui,
                    id,
                    b"JettisonButton",
                    b"Interface\\NeuroNet\\Inventory\\INV_dump.3db",
                    ITEM_SOUND,
                    v(base.x + 0.42, base.y - 0.076, base.z),
                    v(0.014, 0.014, 0.0),
                    0xbc6,
                );
                let q = &mut ship_controls.quantity;
                q[0] = text(
                    ui,
                    id,
                    b"Inv_Jettison_Title",
                    b"SubHeader",
                    v(base.x + 0.62, base.y - 0.121, base.z),
                    (0.26, 0.016),
                    0x638,
                    1,
                    0,
                    false,
                );
                q[1] = create_ui_scroll(
                    ui,
                    id,
                    b"JettisonQuantitySlider",
                    v(base.x + 0.494, base.y - 0.182, base.z),
                    0.253,
                    0.019,
                    0,
                    5,
                    1,
                    true,
                );
                if let Some(s) = q[1]
                    .and_then(|i| ui.widget_mut::<neuron_client::ui::controls::scroll::UiScroll>(i))
                {
                    s.step_mode = true;
                    s.page = 1.0;
                }
                q[2] = text(
                    ui,
                    id,
                    b"JettisonQuantityText",
                    b"Normal",
                    v(base.x + 0.706, base.y - 0.258, base.z),
                    (0.384, 0.06),
                    0x47a,
                    0,
                    0,
                    false,
                );
                q[3] = create_edit_control(
                    ui,
                    id,
                    b"JettisonQuantityEdit",
                    &TextInit {
                        style: Some(b"Normal"),
                        position: v(base.x + 0.864, base.y - 0.258, base.z),
                        width: 0.384,
                        height: 0.06,
                        ..TextInit::default()
                    },
                );
                prop(ui, q[3], Property::Other(0x43, 1, 8));
                prop(ui, q[3], Property::Other(0x44, 1, 0));
                let half = v(0.104, 0.026, 0.0);
                q[4] = wire(
                    ui,
                    id,
                    b"JettisonCancelButton",
                    v(base.x + 0.621, base.y - 0.319, base.z),
                    half,
                    0x639,
                );
                q[5] = text(
                    ui,
                    id,
                    b"JettisonCancelText",
                    b"ButtonText",
                    v(base.x + 0.52, base.y - 0.297, base.z),
                    (0.201, 0.06),
                    0x2148,
                    1,
                    0,
                    true,
                );
                q[6] = wire(
                    ui,
                    id,
                    b"JettisonAcceptButton",
                    v(base.x + 0.621, base.y - 0.391, base.z),
                    half,
                    0x63a,
                );
                q[7] = text(
                    ui,
                    id,
                    b"JettisonAcceptText",
                    b"ButtonText",
                    v(base.x + 0.52, base.y - 0.369, base.z),
                    (0.201, 0.06),
                    0x2146,
                    1,
                    0,
                    true,
                );
            }
        });
        self.cargo_bars = [
            ship_controls.empty,
            ship_controls.full,
            ship_controls.selected,
        ];
        self.cargo_label = ship_controls.label;
        self.info_card_title = ship_controls.title;
        if !docked {
            self.quantity_controls = ship_controls.quantity;
            self.field_93c = 1;
            self.field_940 = 100;
            self.show_quantity_controls(ui, false);
        }
        if own_window {
            self.close_button = close;
            self.trade_route_button = trade_route.0;
            self.trade_route_text = trade_route.1;
        }
    }

    /// `NN_Dealer::Slot45`: the dealer's controls.
    #[allow(clippy::too_many_lines)]
    fn create_dealer_controls(&mut self, ui: &mut Ui, id: NodeId) {
        let trade = self.trade_mode;
        let price_column = if trade == 1 { 0.0 } else { 0.025_f32 };
        let input = self.input.clone();
        let mut transfer = Transfer::default();
        let mut controls = DealerControls::default();
        let mut close = None;
        let mut facts = (None, None, None);
        ui.lend(id, self, |ui| {
            let _ = text(
                ui,
                id,
                b"PlayerTitle",
                b"PageHeader",
                v(f32::from_bits(0x3f87_0a3e), -0.039, 0.0),
                (0.394, 0.03),
                0x2143,
                1,
                0,
                false,
            );
            let price_x = price_column + f32::from_bits(0x3f90_8313);
            for row in 0..ROWS {
                let number = row + 1;
                let offset = f64::from(row as u8) * f64::from(-0.068_f32);
                let row_y = offset as f32;
                let button_y = (offset - 0.131) as f32;
                let _ = wire(
                    ui,
                    id,
                    format!("ItemButton{number}").as_bytes(),
                    v(0.903, button_y, 0.0),
                    v(0.035, 0.0335, 0.0),
                    0,
                );
                let _ = wire(
                    ui,
                    id,
                    format!("ItemView0{number}").as_bytes(),
                    v(1.084, button_y, 0.0),
                    v(0.138, 0.034, 0.0),
                    0,
                );
                let _ = static_control(
                    ui,
                    id,
                    format!("ItemMesh{number}").as_bytes(),
                    PLACEHOLDER_MESH,
                    v(0.903, dsub(row_y, 0.131) as f32, 0.0),
                    v(0.036, 0.041, 0.0),
                    true,
                );
                let _ = text(
                    ui,
                    id,
                    format!("ItemName0{number}").as_bytes(),
                    b"ItemName",
                    v(1.092, dsub(row_y, 0.118) as f32, 0.0),
                    (0.27, 0.04),
                    0,
                    0,
                    0,
                    false,
                );
                let quantity_y = dsub(row_y, 0.148) as f32;
                let _ = text(
                    ui,
                    id,
                    format!("ItemQuantity0{number}").as_bytes(),
                    b"ItemName",
                    v(1.01, quantity_y, 0.0),
                    (0.1, 0.04),
                    0,
                    0,
                    0xbcf,
                    false,
                );
                let _ = text(
                    ui,
                    id,
                    format!("ItemPrice0{number}").as_bytes(),
                    b"ItemName",
                    v(price_x, dsub(row_y, 0.152) as f32, 0.0),
                    (0.12, 0.04),
                    0xbd4,
                    2,
                    0xbd4,
                    false,
                );
                if trade == 1 {
                    let _ = static_control(
                        ui,
                        id,
                        format!("ItemGoodDeal0{number}").as_bytes(),
                        GREEN_SQUARE,
                        v(1.201, quantity_y, 0.0001),
                        v(0.012, 0.012, 0.0),
                        false,
                    );
                }
            }
            let info = v(0.09, -0.537, 0.0);
            let _ = create_rich_text_win(ui, id, b"InfoCard_Info", 1.09, 0.255, info, true);
            facts.0 = create_rich_text_win(ui, id, b"InfoCard_Facts", 0.5, 0.265, info, true);
            flags_and(ui, facts.0, 0xfc);
            facts.1 = create_rich_text_win(
                ui,
                id,
                b"InfoCard_Stats",
                0.29,
                0.265,
                v(0.69, -0.537, 0.0),
                true,
            );
            flags_and(ui, facts.1, 0xfc);
            facts.2 = create_rich_text_win(
                ui,
                id,
                b"InfoCard_Values",
                0.17,
                0.265,
                v(0.99, -0.537, 0.0),
                true,
            );
            flags_and(ui, facts.2, 0xfc);
            let _ = create_ui_scroll(
                ui,
                id,
                b"Inventory_Scroll",
                v(1.2349, -0.099, 0.0),
                0.019,
                0.335,
                0,
                5,
                5,
                false,
            );
            close = button(
                ui,
                id,
                b"Inventory_Close",
                CLOSE_MESH,
                SELECT_SOUND,
                v(1.251, -0.04, 0.0),
                v(0.02, 0.02, 0.0),
                0x409,
            );
            controls.welcome_text = text(
                ui,
                id,
                b"WelcomeText",
                b"SubHeader",
                v(0.645, -0.05, 0.0),
                (0.37, 0.06),
                0,
                1,
                0,
                false,
            );
            make_multi_line(ui, controls.welcome_text);
            let (help_y, line_y) = if trade == 2 {
                (-0.131, -0.072)
            } else {
                (-0.2_f32, -0.143_f32)
            };
            controls.welcome_line = static_control(
                ui,
                id,
                b"WelcomeLine",
                b"Interface\\NeuroNet\\Inventory\\partitionline.3db",
                v(0.643, line_y, 0.0),
                Vector::ZERO,
                false,
            );
            let (title_ids, help_ids) = match trade {
                1 => (Some(0x48b), 0x478),
                2 => (
                    Some(0x486),
                    if input.ship_arch_id != 0 {
                        0x489
                    } else {
                        0x499
                    },
                ),
                3 => (Some(0x48c), 0x47d),
                _ => (None, 0),
            };
            let title = title_ids.map_or_else(Vec::new, |ids| Self::catalog_text(ui, ids, 0x40));
            controls.welcome_help = text(
                ui,
                id,
                b"WelcomeHelp",
                b"Normal",
                v(0.657, help_y, 0.0),
                (0.35, 0.06),
                help_ids,
                0,
                0,
                false,
            );
            make_multi_line(ui, controls.welcome_help);
            if input.base_name_ids != 0 {
                let welcome = if trade == 2 {
                    title
                } else {
                    let base_name =
                        Self::catalog_text(ui, input.base_name_ids.cast_unsigned(), 0x40);
                    let format = Self::catalog_text(ui, 0x477, 0x3f);
                    char_upper(&format_strings(&format, &[&base_name, &title]))
                };
                prop(ui, controls.welcome_text, Property::SetText(Some(&welcome)));
            }
            controls.buy_text = text(
                ui,
                id,
                b"BuyText",
                b"ButtonText",
                v(0.683, -0.081, 0.0),
                (0.164, 0.06),
                0xbc8,
                1,
                0,
                false,
            );
            controls.buy_arrow = static_control(
                ui,
                id,
                b"BuyArrow",
                b"Interface\\NeuroNet\\Inventory\\INV_buyarrow.3db",
                v(0.563, -0.074, 0.0),
                Vector::ZERO,
                false,
            );
            controls.sell_text = text(
                ui,
                id,
                b"SellText",
                b"ButtonText",
                v(0.601, -0.081, 0.0),
                (0.164, 0.06),
                0xbc9,
                1,
                0,
                false,
            );
            controls.sell_arrow = static_control(
                ui,
                id,
                b"SellArrow",
                b"Interface\\NeuroNet\\Inventory\\INV_sellarrow.3db",
                v(0.726, -0.073, 0.0),
                Vector::ZERO,
                false,
            );
            controls.buy_sell_trade_button = create_wire_button_control(
                ui,
                id,
                b"BuySellTradeButton",
                &WireButtonInit {
                    sound: Some(ITEM_SOUND),
                    position: v(0.645, -0.073, 0.0),
                    half_extents: v(0.134, 0.026, 0.0),
                    tooltip: 0xbc8,
                    ..WireButtonInit::default()
                },
            );
            transfer.button = create_wire_static_control(
                ui,
                id,
                b"TransferItemButton",
                &WireButtonInit {
                    position: v(0.502, -0.171, 0.0),
                    half_extents: v(0.035, 0.0335, 0.0),
                    ..WireButtonInit::default()
                },
            );
            transfer.view = create_wire_static_control(
                ui,
                id,
                b"TransferItemView",
                &WireButtonInit {
                    position: v(0.683, -0.171, 0.0),
                    half_extents: v(0.138, 0.034, 0.0),
                    ..WireButtonInit::default()
                },
            );
            transfer.mesh = static_control(
                ui,
                id,
                b"TransferItemMesh",
                PLACEHOLDER_MESH,
                v(0.502, -0.171, 0.0),
                v(0.036, 0.041, 0.0),
                true,
            );
            transfer.name = text(
                ui,
                id,
                b"TransferItemName",
                b"ItemName",
                v(0.691, f32::from_bits(0xbe21_cac0), 0.0),
                (0.27, 0.04),
                0,
                0,
                0,
                false,
            );
            controls.transfer_quantity = text(
                ui,
                id,
                b"TransferItemQuantity",
                b"ItemName",
                v(f32::from_bits(0x3f1b_e76c), -0.188, 0.0),
                (0.1, 0.04),
                0,
                0,
                0xbcf,
                false,
            );
            transfer.damage = damage_bar(
                ui,
                id,
                b"TransferItemDamage",
                v(0.502, f32::from_bits(0xbe4a_c084), 0.001),
            );
            prop(ui, transfer.damage, Property::Other(0x19, 0x10000, 0));
            transfer.price = text(
                ui,
                id,
                b"TransferItemPrice",
                b"ItemName",
                v(price_column + f32::from_bits(0x3f3a_5e36), -0.192, 0.0),
                (0.12, 0.04),
                0xbd4,
                2,
                0xbd4,
                false,
            );
            transfer.good_deal = static_control(
                ui,
                id,
                b"TransferItemGoodDeal",
                GREEN_SQUARE,
                v(0.8, -0.188, 0.001),
                v(0.012, 0.012, 0.0),
                false,
            );
            if let Some(n) = transfer.good_deal.and_then(|i| ui.node_mut(i)) {
                n.hit_priority = 100;
            }
            let (prompt_y, total_y, text_y, slider_y, price_y) = if trade == 2 {
                (f32::from_bits(0xbe7c_ed91), -0.424, -0.337, -0.263, -0.382)
            } else {
                (
                    f32::from_bits(0xbe85_1eb8),
                    -0.461_f32,
                    -0.359_f32,
                    -0.28_f32,
                    -0.41_f32,
                )
            };
            controls.quantity_prompt = text(
                ui,
                id,
                b"QuantityPrompt",
                b"Normal",
                v(0.648, prompt_y, 0.0),
                (0.384, 0.06),
                0x479,
                1,
                0,
                false,
            );
            controls.quantity_slider = create_ui_scroll(
                ui,
                id,
                b"QuantitySlider",
                v(0.494, slider_y, 0.0),
                0.314,
                0.019,
                0,
                5,
                1,
                true,
            );
            if let Some(s) = controls
                .quantity_slider
                .and_then(|i| ui.widget_mut::<neuron_client::ui::controls::scroll::UiScroll>(i))
            {
                s.step_mode = true;
                s.page = 1.0;
            }
            controls.quantity_text = text(
                ui,
                id,
                b"QuantityText",
                b"Normal",
                v(0.706, text_y, 0.0),
                (0.384, 0.06),
                0x47a,
                0,
                0,
                false,
            );
            controls.quantity_price = text(
                ui,
                id,
                b"QuantityPrice",
                b"Normal",
                v(0.706, price_y, 0.0),
                (0.384, 0.06),
                0x47b,
                0,
                0,
                false,
            );
            controls.quantity_total = text(
                ui,
                id,
                b"QuantityTotal",
                b"Normal",
                v(0.706, total_y, 0.0),
                (0.384, 0.06),
                0x47c,
                0,
                0,
                false,
            );
            controls.transfer_price_text = text(
                ui,
                id,
                b"TransferPriceText",
                b"Normal",
                v(0.864, price_y, 0.0),
                (0.384, 0.06),
                0,
                0,
                0,
                false,
            );
            controls.quantity_total_text = text(
                ui,
                id,
                b"QuantityTotalText",
                b"Normal",
                v(0.864, total_y, 0.0),
                (0.384, 0.06),
                0,
                0,
                0,
                false,
            );
            controls.error_help = text(
                ui,
                id,
                b"ErrorHelp",
                b"Normal",
                v(0.645, -0.072, 0.0),
                (0.352, 0.06),
                0,
                0,
                0,
                false,
            );
            make_multi_line(ui, controls.error_help);
            prop(ui, controls.error_help, Property::Colour([0xff; 4], true));
            controls.plus_minus = text(
                ui,
                id,
                b"PlusMinus",
                b"Normal",
                v(0.677, total_y, 0.0),
                (0.05, 0.06),
                0x481,
                0,
                0,
                false,
            );
            controls.quantity_edit = create_edit_control(
                ui,
                id,
                b"QuantityEdit",
                &TextInit {
                    style: Some(b"Normal"),
                    position: v(0.864, text_y, 0.0),
                    width: 0.384,
                    height: 0.06,
                    ..TextInit::default()
                },
            );
            prop(ui, controls.quantity_edit, Property::Other(0x43, 1, 8));
            prop(ui, controls.quantity_edit, Property::Other(0x44, 1, 0));
            // The ship dealer's continue button and text; with a ship of
            // the player's, the way back, the ship's price and the
            // purchase's problem line.
            if trade == 2 {
                controls.continue_button = wire(
                    ui,
                    id,
                    b"ContinueButton",
                    v(0.645, -0.473, 0.0),
                    v(0.134, 0.026, 0.0),
                    0x32c,
                );
                controls.continue_text = text(
                    ui,
                    id,
                    b"ContinueText",
                    b"ButtonText",
                    v(0.643, -0.4816, 0.0),
                    (0.265, 0.06),
                    0x48e,
                    1,
                    0,
                    false,
                );
                if input.ship_arch_id != 0 {
                    controls.back_to_ship_dealer = button(
                        ui,
                        id,
                        b"BackToShipDealer",
                        b"Interface\\neuronet\\inventory\\INV_goback.3db",
                        SELECT_SOUND,
                        v(1.21, -0.04, 0.0),
                        v(0.02, 0.02, 0.0),
                        0x39f,
                    );
                    controls.ship_price = text(
                        ui,
                        id,
                        b"ShipDealerShipPrice",
                        b"SubHeader",
                        v(1.051, -0.072, 0.0),
                        (0.403, 0.03),
                        0x3c9,
                        1,
                        0,
                        false,
                    );
                    controls.ship_buy_problem = text(
                        ui,
                        id,
                        b"ShipBuyProblem",
                        b"SubHeader",
                        v(0.474, -0.431, 0.0),
                        (0.36, 0.06),
                        0,
                        0,
                        0,
                        true,
                    );
                    make_multi_line(ui, controls.ship_buy_problem);
                    prop(
                        ui,
                        controls.ship_buy_problem,
                        Property::Colour([0xff; 4], true),
                    );
                }
            }
        });
        self.transfer = transfer;
        self.dealer_controls = controls;
        self.close_button = close;
        self.info_card_facts = facts.0;
        self.info_card_stats = facts.1;
        self.info_card_values = facts.2;
        if trade == 2 {
            self.field_98c = true;
        }
    }

    fn slot45(&mut self, ui: &mut Ui, id: NodeId) {
        if self.dealer_mode {
            self.create_dealer_controls(ui, id);
        } else {
            self.create_inventory_controls(ui, id);
        }
    }

    // ---- BindControls -----------------------------------------------------

    /// `NN_Inventory::BindControls`: the controls, found by name; the rows'
    /// priorities and properties; the filter; the ship and the list.
    pub(crate) fn bind_controls(&mut self, ui: &mut Ui, id: NodeId) {
        self.need_bind = false;
        self.slot45(ui, id);
        let find = |ui: &Ui, name: &[u8]| find_child(ui, id, name);
        self.inventory_scroll = find(ui, b"Inventory_Scroll");
        self.player_cash = find(ui, b"PlayerCash");
        for (row, r) in self.rows.iter_mut().enumerate() {
            let n = row + 1;
            r.name = find(ui, format!("ItemName0{n}").as_bytes());
            r.view = find(ui, format!("ItemView0{n}").as_bytes());
            r.price = find(ui, format!("ItemPrice0{n}").as_bytes());
            r.quantity = find(ui, format!("ItemQuantity0{n}").as_bytes());
            r.button = find(ui, format!("ItemButton{n}").as_bytes());
            r.mesh = find(ui, format!("ItemMesh{n}").as_bytes());
            r.good_deal = find(ui, format!("ItemGoodDeal0{n}").as_bytes());
            r.damage = find(ui, format!("ItemDamage{n}").as_bytes());
            r.toggle = find(ui, format!("EquipToggle{n}").as_bytes());
        }
        for row in self.rows {
            for c in [row.good_deal, row.mission_text, row.toggle] {
                if let Some(n) = c.and_then(|i| ui.node_mut(i)) {
                    n.hit_priority = 100;
                }
            }
            prop(ui, row.damage, Property::Other(0x19, 0x10000, 0));
            prop(ui, row.toggle, Property::Other(0x34, 1, 0));
            prop(ui, row.button, Property::Other(0x35, 1, 0));
        }
        self.info_card_name = find(ui, b"InfoCard_Name");
        self.info_card_info = find(ui, b"InfoCard_Info");
        self.info_card_view = find(ui, b"InfoCard_View");
        if let Some(close) = find(ui, b"InfoCard_Close")
            && let Some(n) = ui.node_mut(close)
        {
            n.hit_priority = 100;
        }
        self.filter_weapons = find(ui, b"Filter_Weapons");
        self.filter_cargo_bay = find(ui, b"Filter_CargoBay");
        self.filter_equipment = find(ui, b"Filter_Equipment");
        self.filter_commodity = find(ui, b"Filter_Commodity");
        self.filter_ammo = find(ui, b"Filter_Ammo");
        self.ship_view = find(ui, b"ShipView_Control");
        self.ship_info_button = find(ui, b"ShipView_Info");
        let last_mode = self.input.last_mode;
        self.set_mode(ui, id, last_mode, true);
        self.jettison_button = find(ui, b"JettisonButton");
        self.ship_arch_id = self.input.ship_arch_id;
        self.load_ship(ui);
        if !self.dealer_mode {
            self.with_ship_view(ui, ShipHardpoints::build_list);
        }
        self.refresh_item_list(ui);
        self.player_title = find(ui, b"PlayerTitle");
        if !self.dealer_mode && self.dealer.is_none() {
            self.field_4e0 = true;
        }
    }

    /// `NN_Inventory::ToggleEquip(item, state)` of the player's own
    /// inventory. A weapon or equipment: state 1 moves it into the cargo
    /// bay when the hold has room (the "insufficient_cargo_space" voice
    /// otherwise; the detach sound, a weapon's hardpoint out of the weapon
    /// groups), state 0 onto the first free hardpoint that takes it (the
    /// "no_place_to_mount" voice without one; the "mounted" voice, the
    /// mount sound, a gun needing no ammunition into weapon group 0); then,
    /// docked and without a dealer or next to an equipment dealer, the
    /// player's list is sent. Another item, next to an equipment dealer,
    /// is equipped alone of its class (or unequipped) through the server.
    /// The window's own copy of the list changes at once; it is all that
    /// changes next to another dealer (the ship dealer's package), and for
    /// another item without the equipment dealer.
    fn toggle_equip(&mut self, ui: &mut Ui, item: &LoadoutRow, state: i32) {
        let filter = item.view.filter_mode;
        let dealer_trade = self.dealer_trade_mode(ui);
        let through_server = dealer_trade == Some(3);
        let mut change = EquipChange::default();
        let Some(at) = self.ship_loadout.iter().position(|r| {
            r.id == item.id
                && r.view.arch_id == item.view.arch_id
                && r.hardpoint == item.hardpoint
                && r.equipped == item.equipped
        }) else {
            return;
        };
        if filter != 0 && filter != 2 {
            if !through_server {
                let class = |r: &LoadoutRow| r.view.equipment.as_ref().map(|e| e.class_type);
                let own = class(item);
                if state == 0 && own.is_some() {
                    for other in &mut self.ship_loadout {
                        if class(other) == own {
                            other.equipped = false;
                        }
                    }
                }
                self.ship_loadout[at].equipped = state == 0;
                return;
            }
            let modify = |row: &LoadoutRow, equipped: bool| ItemChange {
                id: row.id,
                hardpoint: row.hardpoint.clone(),
                equipped,
            };
            if state != 0 {
                change.modify.push(modify(item, false));
            } else {
                if let Some(class) = item.view.equipment.as_ref().map(|e| e.class_type) {
                    for other in &self.ship_loadout {
                        if other.id != item.id
                            && other
                                .view
                                .equipment
                                .as_ref()
                                .is_some_and(|e| e.class_type == class)
                        {
                            change.modify.push(modify(other, false));
                        }
                    }
                }
                change.modify.push(modify(item, true));
            }
            ui.request(crate::client::ClientRequest::EquipChange(change));
            return;
        }
        self.focus_item =
            Some(item.id).filter(|&id| id != game_sim::data::equip_desc::SUB_OBJECT_ID_NONE);
        if state != 0 {
            let volume = item.view.equipment.as_ref().map_or(0.0, |e| e.volume);
            let count = item.count.max(1);
            #[allow(clippy::cast_possible_truncation)]
            let need = (f64::from(count) * f64::from(volume)) as i64 as u32;
            #[allow(clippy::cast_possible_truncation)]
            // `Ship.GetCargoCapacityAndUsed`: the ship's hold and the cargo
            // of the window's list.
            let (capacity, used) = self.hold(ui);
            #[allow(clippy::cast_possible_truncation)]
            let free = (f64::from(capacity) - f64::from(used)) as i64 as u32;
            if need > free {
                change.voice = Some(neuron_core::id::create_id(b"insufficient_cargo_space"));
                ui.request(crate::client::ClientRequest::EquipChange(change));
                return;
            }
            ui.services.play_or_rewind_ui_sound_slot(0x11);
            if filter == 0
                && let Some(hardpoint) = item.hardpoint.clone()
            {
                change.weapon_group = Some(GroupChange::Remove(hardpoint));
            }
            change.loadout.push(ItemChange {
                id: item.id,
                hardpoint: None,
                equipped: false,
            });
            let moved = LoadoutRow {
                hardpoint: None,
                equipped: false,
                ..item.clone()
            };
            let flag = self.show_flag(ui);
            let _ = self.show_item(ui, Some(&moved), flag);
            self.ship_loadout[at] = moved;
        } else {
            let hardpoint = self
                .ship_view
                .and_then(|v| ui.widget::<ShipViewControl>(v))
                .and_then(|v| v.hardpoints.find_for_good(&item.view.mount, false))
                .map(<[u8]>::to_vec);
            let Some(hardpoint) = hardpoint else {
                change.voice = Some(neuron_core::id::create_id(b"no_place_to_mount"));
                ui.request(crate::client::ClientRequest::EquipChange(change));
                return;
            };
            change.voice = Some(neuron_core::id::create_id(b"mounted"));
            if let Some(slot) = item
                .view
                .equipment
                .as_ref()
                .and_then(|e| mount_sound_slot(e.class_type))
            {
                ui.services.play_or_rewind_ui_sound_slot(slot);
            }
            if item
                .view
                .equipment
                .as_ref()
                .is_some_and(|e| e.class_type == 0x11 && e.ammo_free_gun)
            {
                change.weapon_group = Some(GroupChange::Add(hardpoint.clone()));
            }
            let mounted = LoadoutRow {
                hardpoint: Some(hardpoint.clone()),
                equipped: true,
                ..item.clone()
            };
            change.loadout.push(ItemChange {
                id: item.id,
                hardpoint: Some(hardpoint),
                equipped: true,
            });
            let flag = self.show_flag(ui);
            let _ = self.show_item(ui, Some(&mounted), flag);
            self.ship_loadout[at] = mounted;
        }
        // Next to another dealer the change stays in the window's copy
        // (`RefreshView`).
        if dealer_trade.is_some() && !through_server {
            change.loadout.clear();
            let rows = self.ship_loadout.clone();
            self.view_load_equipment(ui, &rows);
        }
        if !self.input.docked() {
            change.loadout.clear();
        }
        if !change.loadout.is_empty() {
            change.order = self.ship_loadout.iter().map(|r| r.id).collect();
        }
        ui.request(crate::client::ClientRequest::EquipChange(change));
    }

    /// The window's ship view finds a hardpoint for `good`'s good
    /// (`FindHardpointForGood(Good->Id, first_match)`); a window without a
    /// view finds none.
    fn view_has_hardpoint(&self, ui: &Ui, good: &StockedGood, first_match: bool) -> bool {
        self.ship_view
            .and_then(|v| ui.widget::<ShipViewControl>(v))
            .is_some_and(|v| {
                v.hardpoints
                    .find_for_good(&good.mount, first_match)
                    .is_some()
            })
    }

    /// `FInventoryShipModel::ShowItem(item, flag, mode)`, `mode` the
    /// item's filter mode: no item clears the view's selection; an item
    /// in the cargo bay selects its hp class under the weapons and
    /// equipment filters and none otherwise; a mounted item selects its
    /// hp class too, and the reference then selects the instance on its
    /// hardpoint, which the view's missing equipment instances leave
    /// unselected (D1143). False without a ship view.
    fn show_item(&self, ui: &mut Ui, item: Option<&LoadoutRow>, flag: bool) -> bool {
        use super::ship_hardpoints::GoodMount;
        self.with_ship_view_control(ui, |view| match item {
            None => view.select_mount(GoodMount::default(), false),
            Some(item) if item.hardpoint.is_none() && !matches!(item.view.filter_mode, 0 | 2) => {
                view.select_mount(GoodMount::default(), flag);
            }
            Some(item) => view.select_mount(item.view.mount.clone(), flag),
        })
        .is_some()
    }

    /// `NnInventoryShowFlag`: true without a dealer or next to the ship or
    /// equipment dealer.
    fn show_flag(&self, ui: &Ui) -> bool {
        self.dealer.is_none() || matches!(self.dealer_trade_mode(ui), Some(2 | 3))
    }

    /// The window's ship view control, given to `f`.
    fn with_ship_view_control<R>(
        &self,
        ui: &mut Ui,
        f: impl FnOnce(&mut ShipViewControl) -> R,
    ) -> Option<R> {
        Some(f(ui.widget_mut::<ShipViewControl>(self.ship_view?)?))
    }

    /// The ship view's hardpoints, given to `f`.
    fn with_ship_view<R>(
        &self,
        ui: &mut Ui,
        f: impl FnOnce(&mut ShipHardpoints) -> R,
    ) -> Option<R> {
        let view = ui.widget_mut::<ShipViewControl>(self.ship_view?)?;
        Some(f(&mut view.hardpoints))
    }

    /// `FInventoryShipModel::LoadShip(player's list)`'s view: the view
    /// emptied (`Reset`); with the player's ship, its model
    /// (`ShipViewControl::LoadShip`) and the list's items on their
    /// hardpoints (`LoadEquipment`).
    fn load_ship(&mut self, ui: &mut Ui) {
        let model = Rc::clone(&self.input.ship_model);
        let loadout = self.input.loadout.clone();
        self.load_ship_from(ui, &loadout, &model, true);
    }

    /// `RefreshItemList`'s reload when the player's collision groups
    /// changed since the view's hull last showed them (`+0x90c`, checked
    /// with the loadout's change and a ship): the window's ship archetype
    /// loaded again with the player's ship's damage (`LoadEquipment(null)`,
    /// `SetInstance(-1)`, `LoadShip(ship, true, true)`). Whether they had
    /// changed.
    fn reload_damaged_hull(&mut self, ui: &mut Ui) -> bool {
        let revision = self.input.ship_damage_key.1;
        if self.input.ship_arch_id == 0 || self.field_90c == Some(revision) {
            return false;
        }
        self.field_90c = Some(revision);
        let ship = self.ship_arch_id;
        let model = Rc::clone(&self.input.ship_model);
        let damage = Rc::clone(&self.input.ship_damage);
        let Some(id) = self
            .ship_view
            .filter(|_| ship != 0 && model.ship_arch_id == ship)
        else {
            return true;
        };
        ui.with_widget(id, (), |w, ui| {
            if let Some(view) = w.as_any_mut().downcast_mut::<ShipViewControl>() {
                view.load_ship(ui, ship, &model.mesh, &model.materials, true, Some(&damage));
            }
        });
        true
    }

    /// `FInventoryShipModel::LoadShip(source)`: [`Self::load_ship`] with
    /// `source`'s items on the hull `model` (the window's `ShipArchId`'s;
    /// another archetype's leaves the view empty), with the player's
    /// ship's damage when `damaged` (`LoadShip`'s flag: set by the
    /// window's open, its close, a sale and the ship dealer's
    /// `RestorePlayerShipView`; clear for `TransferEquipmentFromDealer`
    /// and `ShowShipPackage`).
    fn load_ship_from(
        &mut self,
        ui: &mut Ui,
        loadout: &[LoadoutRow],
        model: &Rc<super::ship_hardpoints::ShipModel>,
        damaged: bool,
    ) {
        let ship = self.ship_arch_id;
        let damage = damaged.then(|| Rc::clone(&self.input.ship_damage));
        // `Reset` and `LoadShip` leave the hardpoint list, which only
        // `BuildHardpointList` makes.
        self.with_ship_view(ui, |view| view.reload(ShipHardpoints::default()));
        if let Some(view) = self
            .ship_view
            .and_then(|v| ui.widget_mut::<ShipViewControl>(v))
        {
            view.reset_instance();
        }
        if ship == 0 {
            return;
        }
        // `Clear`, the hull and the list into the view, then the list kept
        // sorted (`SortFrom`).
        self.ship_loadout.clear();
        if model.ship_arch_id == ship {
            self.with_ship_view(ui, |view| {
                view.reload(model.view());
                view.load_equipment(attached_hardpoints(loadout));
            });
            // `ShipView->LoadShip(ship, true, flag)` and `LoadEquipment(source)`.
            if let Some(id) = self.ship_view {
                ui.with_widget(id, (), |w, ui| {
                    if let Some(view) = w.as_any_mut().downcast_mut::<ShipViewControl>() {
                        view.load_ship(
                            ui,
                            ship,
                            &model.mesh,
                            &model.materials,
                            true,
                            damage.as_deref(),
                        );
                        view.load_equipment_models(
                            ui,
                            &equipment_items(loadout),
                            &model.attachments,
                        );
                        view.equipment_shown = true;
                    }
                });
            }
        }
        self.sort_from(ui, loadout);
        // Every item with a good is this model's from here on (`set_owner`).
        let owner = if self.dealer_mode {
            RowOwner::Dealer
        } else {
            RowOwner::Inventory
        };
        for row in &mut self.ship_loadout {
            if row.view.arch_good.is_some() {
                row.owner = owner;
            }
        }
    }

    /// `FInventoryShipModel::MountItem(desc, hardpoint, count, sound)` on
    /// this window's list: `count` (0: the row's) of `row` onto the
    /// hardpoint (`None`: the cargo bay) of a hull with `hold` of space.
    /// Into the cargo bay it needs the room (the volume of at least one
    /// unit, truncated, against the free space, truncated, compared
    /// unsigned) and goes unmounted; onto a hardpoint the ship view must
    /// have it, and it goes mounted. The row is added as
    /// `add_equipment_item` adds it (a combinable good onto its first line
    /// of the same archetype), and the view shows the list's items again.
    /// With `sound`, the click's: a refusal is the "insufficient_cargo_space"
    /// voice, a success the bay's sound (0x10) or the item's mount sound.
    fn mount_item(
        &mut self,
        ui: &mut Ui,
        row: &LoadoutRow,
        hardpoint: Option<&[u8]>,
        count: i32,
        hold: f32,
        sound: bool,
    ) -> bool {
        if self.ship_view.is_none() {
            return false;
        }
        let mount = if count == 0 { row.count } else { count };
        let volume = row.view.equipment.as_ref().map_or(0.0, |e| e.volume);
        let units = mount.max(1);
        let need = trunc_to_i32(f64::from(units) * f64::from(volume)).cast_unsigned();
        let (capacity, used) = if self.ship_arch_id == 0 {
            (0.0, 0.0)
        } else {
            (hold, f64::from(cargo_occupied(&self.ship_loadout)))
        };
        let free = trunc_to_i32(f64::from(capacity) - used).cast_unsigned();
        let no_room = need > free;
        let refuse = |ui: &mut Ui| {
            if sound {
                ui.request(crate::client::ClientRequest::NnVoice(
                    neuron_core::id::create_id(b"insufficient_cargo_space"),
                ));
            }
            false
        };
        let mut added = row.clone();
        added.count = mount;
        match hardpoint {
            None => {
                if no_room {
                    return refuse(ui);
                }
                added.hardpoint = None;
                added.equipped = false;
            }
            Some(name) => {
                let has = self
                    .ship_view
                    .and_then(|v| ui.widget::<ShipViewControl>(v))
                    .is_some_and(|v| {
                        v.hardpoints
                            .summary()
                            .iter()
                            .any(|(n, _)| n.eq_ignore_ascii_case(name))
                    });
                if !has {
                    return refuse(ui);
                }
                added.hardpoint = Some(name.to_vec());
                added.equipped = true;
            }
        }
        if sound {
            let slot = if added.hardpoint.is_none() {
                Some(BAY_SOUND)
            } else {
                added
                    .view
                    .equipment
                    .as_ref()
                    .and_then(|e| mount_sound_slot(e.class_type))
            };
            if let Some(slot) = slot {
                ui.services.play_or_rewind_ui_sound_slot(slot);
            }
        }
        add_equipment_row(&mut self.ship_loadout, added);
        let rows = self.ship_loadout.clone();
        self.view_load_equipment(ui, &rows);
        true
    }

    /// `FInventoryShipModel::RemoveItem(desc, count)` on this window's
    /// list: `count` (0: all) of the row with `id`, the row gone when that
    /// is all of it (compared unsigned); the view shows the list again.
    fn remove_item(&mut self, ui: &mut Ui, id: u16, count: i32) -> bool {
        let Some(index) = self.ship_loadout.iter().position(|r| r.id == id) else {
            return false;
        };
        self.remove_item_at(ui, index, count)
    }

    /// `RemoveItem` of the row at `index`: a package's items have no ids of
    /// their own yet, and the reference finds the item by its address.
    fn remove_item_at(&mut self, ui: &mut Ui, index: usize, count: i32) -> bool {
        if index >= self.ship_loadout.len() {
            return false;
        }
        let take = if count == 0 {
            self.ship_loadout[index].count
        } else {
            count
        }
        .cast_unsigned();
        let have = self.ship_loadout[index].count.cast_unsigned();
        if take >= have {
            self.ship_loadout.remove(index);
        } else {
            self.ship_loadout[index].count = (have - take).cast_signed();
        }
        let rows = self.ship_loadout.clone();
        self.view_load_equipment(ui, &rows);
        true
    }

    /// `NnInventory::TransferEquipmentFromDealer` on the player's window
    /// next to a ship dealer: the dealer's model takes the player's list
    /// (on the package's hull); its items, most expensive first at the
    /// base (an item without a good, an engine, a scanner, a tractor or a
    /// power plant stays; no market or a price of 0 ranks first), move onto
    /// this window's ship (the package's hull) where the ship view finds a
    /// free hardpoint, else into the cargo bay; nanobots and shield
    /// batteries capped at the hull's limits; a stack that does not fit
    /// moves as many units as the hold takes. Then both selections clear.
    fn transfer_equipment_from_dealer(&mut self, ui: &mut Ui, id: NodeId) {
        let Some(dealer) = self.dealer else {
            return;
        };
        let Some(hull) = ui
            .widget::<NnInventory>(dealer)
            .and_then(|d| d.package.clone())
        else {
            return;
        };
        let player = self.input.loadout.clone();
        let market = self.input.market.clone();
        let mut loaded = None;
        ui.lend(id, self, |ui| {
            loaded = with_window(ui, Some(dealer), |d, ui, _| {
                d.load_ship_from(ui, &player, &hull.model, false);
                d.ship_loadout.clone()
            });
        });
        let Some(source) = loaded else {
            return;
        };
        // Engine 0xc, scanner 0x14, tractor 0x16, power plant 0xb.
        let fixed = |row: &LoadoutRow| {
            row.view.arch_good.is_none()
                || row
                    .view
                    .equipment
                    .as_ref()
                    .is_some_and(|e| matches!(e.class_type, 0xb | 0xc | 0x14 | 0x16))
        };
        let mut records: Vec<(u16, f32)> = source
            .iter()
            .map(|row| match market.as_deref() {
                None => (row.id, 100_000_000.0),
                Some(_) if fixed(row) => (0, 0.0),
                Some(m) => {
                    let good = row.view.arch_good.as_ref().map_or(0, |g| g.id);
                    let price = client_market::price(&m.market, good);
                    let price = if f64::from(price) == 0.0 {
                        100_000_000.0
                    } else {
                        price
                    };
                    (row.id, price)
                }
            })
            .collect();
        loop {
            let mut sorted = true;
            for index in 0..records.len().saturating_sub(1) {
                if records[index].1 < records[index + 1].1 {
                    records.swap(index, index + 1);
                    sorted = false;
                }
            }
            if sorted {
                break;
            }
        }
        let nanobot = neuron_core::id::create_id(b"ge_s_repair_01");
        let battery = neuron_core::id::create_id(b"ge_s_battery_01");
        for (item, _) in records {
            if item == 0 {
                continue;
            }
            let Some(row) = ui
                .widget::<NnInventory>(dealer)
                .and_then(|d| d.ship_loadout.iter().find(|r| r.id == item).cloned())
            else {
                continue;
            };
            let hardpoint: Option<Vec<u8>> = self
                .ship_view
                .and_then(|v| ui.widget::<ShipViewControl>(v))
                .and_then(|v| v.hardpoints.find_for_good(&row.view.mount, false))
                .map(<[u8]>::to_vec);
            let mut mount = row.count;
            let limit = if row.view.arch_id == nanobot {
                Some(hull.nanobot_limit)
            } else if row.view.arch_id == battery {
                Some(hull.battery_limit)
            } else {
                None
            };
            if let Some(limit) = limit
                && mount > limit
                && limit >= 0
            {
                mount = limit;
            }
            let mut moved = 0;
            if self.mount_item(ui, &row, hardpoint.as_deref(), mount, hull.hold_size, false) {
                moved = mount;
            } else if row.count > 1 && row.view.arch_id != 0 {
                let volume = row.view.equipment.as_ref().map_or(0.0, |e| e.volume);
                if volume > 0.0 {
                    let free = (f64::from(hull.hold_size)
                        - f64::from(cargo_occupied(&self.ship_loadout)))
                        as f32;
                    let fit = trunc_to_i32(f64::from(free) / f64::from(volume)).min(mount);
                    if fit > 0
                        && self.mount_item(
                            ui,
                            &row,
                            hardpoint.as_deref(),
                            fit,
                            hull.hold_size,
                            false,
                        )
                    {
                        moved = fit;
                    }
                }
            }
            if moved > 0 {
                ui.lend(id, self, |ui| {
                    let _ =
                        with_window(ui, Some(dealer), |d, ui, _| d.remove_item(ui, item, moved));
                });
            }
        }
        self.clear_selection(ui, id);
        ui.lend(id, self, |ui| {
            let _ = with_window(ui, Some(dealer), |d, ui, did| d.clear_selection(ui, did));
        });
    }

    /// `NnInventory::TakeDealerSelection` (`nn_inventory.cpp:1406`): the
    /// chosen quantity of the ship dealer's selected item, first taken off
    /// its hardpoint, onto this window's ship: the first free hardpoint
    /// that takes it, else the cargo bay. The dealer loses what went over.
    fn take_dealer_selection(&mut self, ui: &mut Ui, id: NodeId) {
        let Some(dealer) = self.dealer else { return };
        let mut chosen = None;
        ui.lend(id, self, |ui| {
            chosen = with_window(ui, Some(dealer), |d, ui, _| {
                let index = d.selected_loadout_index(ui)?;
                if d.field_988 == 0 {
                    return None;
                }
                let row = &mut d.ship_loadout[index];
                row.hardpoint = None;
                row.equipped = false;
                Some((index, row.clone(), d.field_988))
            })
            .flatten();
        });
        let Some((index, row, count)) = chosen else {
            return;
        };
        let hardpoint: Option<Vec<u8>> = self
            .ship_view
            .and_then(|v| ui.widget::<ShipViewControl>(v))
            .and_then(|v| v.hardpoints.find_for_good(&row.view.mount, false))
            .map(<[u8]>::to_vec);
        let (hold, _) = self.hold(ui);
        if self.mount_item(ui, &row, hardpoint.as_deref(), count, hold, true) {
            ui.lend(id, self, |ui| {
                let _ = with_window(ui, Some(dealer), |d, ui, _| {
                    d.remove_item_at(ui, index, count)
                });
            });
        }
    }

    /// The other way (`NnDealer::SetProperty`, `nn_dealer.cpp:1147`): the
    /// chosen quantity of this window's selected item, no longer mounted,
    /// back into the ship dealer's list (`AddItem`, sound 0x10), and this
    /// window's selection cleared.
    fn give_selection_to_dealer(&mut self, ui: &mut Ui, id: NodeId) {
        let (Some(dealer), Some(index)) = (self.dealer, self.selected_loadout_index(ui)) else {
            return;
        };
        let count = ui.widget::<NnInventory>(dealer).map_or(0, |d| d.field_988);
        if count == 0 {
            return;
        }
        self.ship_loadout[index].equipped = false;
        let mut row = self.ship_loadout[index].clone();
        row.count = count;
        ui.lend(id, self, |ui| {
            let _ = with_window(ui, Some(dealer), |d, ui, _| {
                add_equipment_row(&mut d.ship_loadout, row);
                ui.services.play_or_rewind_ui_sound_slot(BAY_SOUND);
            });
        });
        self.remove_item_at(ui, index, count);
        self.clear_selection(ui, id);
    }

    /// `NnDealer::ShowShipPackage(good)`: only the ship dealer (trade mode
    /// 2) shows packages; no ship until the package resolves, the
    /// partner's filter, then the client is asked for the package (its
    /// hull's model, its first addon list and the hull's price), which
    /// [`set_ship_package`] shows.
    fn show_ship_package(&mut self, ui: &mut Ui, id: NodeId, good_id: u32) {
        if self.trade_mode != 2 {
            return;
        }
        self.ship_arch_id = 0;
        if let Some(mode) = self
            .inventory
            .and_then(|i| ui.widget::<NnInventory>(i))
            .map(|i| i.mode)
        {
            self.mode = mode;
        }
        ui.request(crate::client::ClientRequest::ShipPackage {
            window: id,
            good_id,
        });
    }

    /// `FInventoryShipModel::SortFrom(source)`: the window's list replaced
    /// by `source`'s items in display order ([`Self::sorted_loadout`]).
    fn sort_from(&mut self, ui: &Ui, source: &[LoadoutRow]) {
        self.ship_loadout = self.sorted_loadout(ui, source);
    }

    /// `ShipView->LoadEquipment(list)`: the list's items on their
    /// hardpoints, and their models on the ship
    /// ([`ShipViewControl::load_equipment_models`]).
    fn view_load_equipment(&self, ui: &mut Ui, rows: &[LoadoutRow]) {
        self.with_ship_view(ui, |view| view.load_equipment(attached_hardpoints(rows)));
        let Some(id) = self.ship_view else {
            return;
        };
        let attachments = Rc::clone(&self.input.ship_model.attachments);
        let items = equipment_items(rows);
        ui.with_widget(id, (), |w, ui| {
            if let Some(view) = w.as_any_mut().downcast_mut::<ShipViewControl>() {
                view.load_equipment_models(ui, &items, &attachments);
            }
        });
    }

    /// `ShipView->LoadEquipment(list)` after the player's list changed
    /// (a purchase, a sale): the items on their hardpoints again.
    fn load_equipment(&self, ui: &mut Ui) {
        let loadout = self.input.loadout.clone();
        self.view_load_equipment(ui, &loadout);
    }

    // ---- the filter and the selection ---------------------------------------

    /// `UpdateFilterButtons`.
    fn update_filter_buttons(&self, ui: &mut Ui) {
        for (button, mode) in [
            (self.filter_cargo_bay, 3),
            (self.filter_weapons, 0),
            (self.filter_equipment, 2),
            (self.filter_commodity, 4),
            (self.filter_ammo, 1),
        ] {
            prop(
                ui,
                button,
                Property::Other(0xc, usize::from(self.mode == mode), 0),
            );
        }
    }

    /// `NN_Inventory::BuyFromDealer(count)` from the dealer's side: nothing
    /// for a count of 0 or a good not on the list; otherwise the purchase
    /// asked of the client ([`DealerBuy`], which lowers the stock, asks the
    /// server and pays) and the partner's `+0x4e5` cleared and `+0x3b8`
    /// set. The equipment dealer's good goes onto the partner's hint
    /// hardpoint (with the mount sound, the "mounted" voice and, for a gun
    /// needing no ammunition, weapon group 0), into the bay mounted (a
    /// single cargo-bay item with nothing of its class equipped, "mounted")
    /// or into the hold ("loaded_into_cargo_hold"); the other dealers' into
    /// the hold with no voice. The good's ammunition package follows.
    /// Outside the ship dealer the partner remembers the good (`+0x3bc`)
    /// for its next list refresh: under the weapons or equipment filter as
    /// a good whose hardpoint the refresh checks (`+0x3b9`), else as one the
    /// dealer's update checks (`+0x3c0`).
    fn buy_from_dealer(&mut self, ui: &mut Ui, id: NodeId, count: i32) {
        if count == 0 {
            return;
        }
        let good_id = self.selected_market_good(ui);
        let Some(good) = self
            .input
            .market
            .as_deref()
            .and_then(|m| m.stocked.iter().find(|g| g.good_id == good_id).cloned())
        else {
            return;
        };
        let in_stock = self
            .input
            .market
            .as_deref()
            .and_then(|m| m.market.get(&good_id))
            .is_some_and(|e| e.stock > 0);
        if !in_stock {
            return;
        }
        let hint = self
            .inventory
            .and_then(|i| ui.widget::<NnInventory>(i))
            .and_then(|p| p.hint_hardpoint.clone());
        let (partner, _) = self.partner_ship(ui);
        let input = &self.input;
        let equipment = good.equipment.as_ref();
        let mut placement = BuyPlacement::Hold;
        let mut voice = None;
        let mut weapon_group = false;
        if self.trade_mode == 3 {
            let nanobot = neuron_core::id::create_id(b"ge_s_repair_01");
            let battery = neuron_core::id::create_id(b"ge_s_battery_01");
            // `HasEquippedOfClass`: an equipped item of the good's class in
            // the partner's list.
            let equipped_of_class = equipment.is_some_and(|e| {
                partner.iter().any(|r| {
                    r.equipped
                        && r.view
                            .equipment
                            .as_ref()
                            .is_some_and(|v| v.class_type == e.class_type)
                })
            });
            if let Some(name) = hint {
                placement = BuyPlacement::Hardpoint(name);
                voice = Some(neuron_core::id::create_id(b"mounted"));
                weapon_group = equipment.is_some_and(|e| e.class_type == 0x11 && e.ammo_free_gun);
                // `PlayMountSound`, at the click.
                if let Some(slot) = equipment.and_then(|e| mount_sound_slot(e.class_type)) {
                    ui.services.play_or_rewind_ui_sound_slot(slot);
                }
            } else if good.filter_mode == 3
                && count == 1
                && good.arch_id != nanobot
                && good.arch_id != battery
                && !equipped_of_class
            {
                placement = BuyPlacement::MountedCargo;
                voice = Some(neuron_core::id::create_id(b"mounted"));
            } else {
                voice = Some(neuron_core::id::create_id(b"loaded_into_cargo_hold"));
            }
        }
        let ammo = good.free_ammo.as_ref().map(|f| AmmoPackage {
            arch_id: f.arch_id,
            good_id: f.good_id,
            count: f.count,
            volume: f.equipment_volume,
            gun_volume: equipment.map_or(0.0, |e| e.volume),
            hold_size: input.hold_size,
            cargo_used: input.cargo_used,
            room: input.max_player_ammo - carried_count(&partner, f.arch_id),
        });
        ui.request(crate::client::ClientRequest::DealerBuy(DealerBuy {
            good_id,
            arch_id: good.arch_id,
            count,
            package_price: self.market_package_price(ui, good_id),
            placement,
            voice,
            weapon_group,
            ammo,
        }));
        let ship_dealer = self.trade_mode == 2;
        if let Some(partner) = self.inventory {
            ui.lend(id, self, |ui| {
                let _ = with_window(ui, Some(partner), |w, _, _| {
                    w.result_4e5 = false;
                    w.field_3b8 = true;
                    if !ship_dealer {
                        w.field_3bc = good_id;
                        if w.mode == 0 || w.mode == 2 {
                            w.field_3b9 = true;
                        } else {
                            w.field_3c0 = true;
                        }
                    }
                });
            });
        }
    }

    /// `GetSelectedItem` of the player's inventory: the selected row's
    /// item, counting the ship view's hardpoint rows of the window's
    /// filter first (an empty hardpoint's row has none), then the items of
    /// the filter, an equipped weapon or equipment not among them.
    fn selected_loadout_item(&self, ui: &Ui) -> Option<LoadoutRow> {
        self.selected_loadout_index(ui)
            .map(|index| self.ship_loadout[index].clone())
    }

    /// The place of [`Self::selected_loadout_item`] in the window's list.
    fn selected_loadout_index(&self, ui: &Ui) -> Option<usize> {
        // A ship dealer's rows are its package's loadout, every filter.
        let all_modes = self.dealer_mode && self.trade_mode == 2;
        if (self.dealer_mode && !all_modes) || self.selected_index == -1 || self.ship_arch_id == 0 {
            return None;
        }
        let rows = &self.ship_loadout;
        let mut index = usize::try_from(self.selected_index).ok()?;
        if !all_modes {
            // The hardpoint rows of the mode first: an empty one selects none.
            let list = self
                .ship_view
                .and_then(|v| ui.widget::<ShipViewControl>(v))
                .map(|v| v.hardpoints.list())
                .unwrap_or_default();
            for entry in list
                .iter()
                .filter(|e| (if e.group == 1 { 2 } else { 0 }) == self.mode)
            {
                if index == 0 {
                    return rows.iter().position(|r| {
                        r.hardpoint
                            .as_deref()
                            .is_some_and(|h| h.eq_ignore_ascii_case(&entry.name))
                    });
                }
                index -= 1;
            }
        }
        rows.iter()
            .enumerate()
            .filter(|(_, r)| {
                r.view.filter_mode != 5 && (all_modes || r.view.filter_mode == self.mode)
            })
            .filter(|(_, r)| !(r.equipped && (self.mode == 0 || self.mode == 2)))
            .nth(index)
            .map(|(at, _)| at)
    }

    /// `NN_Inventory::SelectRow(row)` of the player's inventory: the row at
    /// the first row's offset selected (row -1 back to the list's top);
    /// with a dealer, its quantity at the item's count (the slider's range
    /// up to it when above 1) and its selection cleared; then the item on
    /// the ship model (`ShowItem`).
    fn select_row(&mut self, ui: &mut Ui, id: NodeId, row: i32) {
        self.show_quantity_controls(ui, false);
        if row == -1 {
            self.first_row = 0;
            prop(ui, self.inventory_scroll, Property::ScrollValue(0));
        }
        let flag = self.show_flag(ui);
        self.selected_index = self.first_row + row;
        if let Some(dealer) = self.dealer {
            self.select_row_quantity(ui, id, dealer);
        }
        let item = self.selected_loadout_item(ui);
        let _ = self.show_item(ui, item.as_ref(), flag);
    }

    /// `SelectRow`'s dealer part: the dealer's quantity at the selected
    /// item's count, its selection cleared.
    fn select_row_quantity(&mut self, ui: &mut Ui, id: NodeId, dealer: NodeId) {
        let count = self.selected_loadout_item(ui).map_or(1, |r| r.count);
        ui.lend(id, self, |ui| {
            let _ = with_window(ui, Some(dealer), |d, ui, did| {
                let c = d.dealer_controls;
                if count > 1 {
                    prop(ui, c.quantity_slider, Property::ScrollRange(1, count));
                }
                d.field_988 = count;
                prop(ui, c.quantity_slider, Property::ScrollValue(count));
                let digits: Vec<u16> = count.to_string().encode_utf16().collect();
                prop(ui, c.quantity_edit, Property::SetText(Some(&digits)));
                d.clear_selection(ui, did);
            });
        });
    }

    /// `NN_Inventory::SellSelected(count)`: nothing for a count of 0, no
    /// selected item or a good not on the base's market; otherwise the
    /// count capped by the item's (unsigned), the cash (a used item, not a
    /// commodity, not combinable and in the saved list, fetches
    /// `ftol(health * count * (price * 0.3 + 0.499999))`; anything else
    /// `ftol(price * count)`), the sale asked of the client
    /// ([`DealerSell`]), `+0x3b8` set and `+0x4e5` cleared; then the
    /// navigation bar's repair tab refreshed. Under the weapons filter the
    /// item's hardpoint leaves the weapon groups first.
    fn sell_selected(&mut self, ui: &mut Ui, count: i32) {
        if count == 0 {
            return;
        }
        let Some(item) = self.selected_loadout_item(ui) else {
            return;
        };
        if self.mode == 0
            && let Some(hardpoint) = item.hardpoint.clone()
        {
            ui.request(crate::client::ClientRequest::EquipChange(EquipChange {
                weapon_group: Some(GroupChange::Remove(hardpoint)),
                ..EquipChange::default()
            }));
        }
        let good_id = item.view.arch_good.as_ref().map_or(0, |g| g.id);
        let on_market = self
            .input
            .market
            .as_deref()
            .is_some_and(|m| m.market.contains_key(&good_id));
        if on_market {
            let mut count = count;
            if item.count.cast_unsigned() < count.cast_unsigned() {
                count = item.count;
            }
            let price = self
                .input
                .market
                .as_deref()
                .map_or(0.0, |m| client_market::price(&m.market, good_id));
            let combinable = item.view.arch_good.as_ref().is_some_and(|g| g.combinable);
            let cash =
                if item.view.filter_mode != 4 && !combinable && self.saved_ids.contains(&item.id) {
                    let unit =
                        f64::from(price) * 0.300_000_011_920_928_96 + 0.499_998_986_721_038_8;
                    trunc_to_i32(f64::from(item.health) * f64::from(count) * unit)
                } else {
                    trunc_to_i32(f64::from(price) * f64::from(count))
                };
            self.field_3b8 = true;
            ui.request(crate::client::ClientRequest::DealerSell(DealerSell {
                good_id,
                item_id: item.id,
                count,
                cash,
            }));
            self.result_4e5 = false;
        }
        crate::base::nav_services::refresh_bar_repair_tab(ui, false);
    }

    /// `NN_Dealer::GetSelectedMarketGood`: with a selection in a commodity
    /// or equipment dealer at a base with a market, the good of the
    /// selected row of the list `RefreshMarketList` shows (the category's
    /// goods in its order, those in stock, in the equipment dealer only
    /// those of its filter); 0 otherwise.
    #[must_use]
    pub fn selected_market_good(&self, ui: &Ui) -> u32 {
        if self.selected_index == -1 || !matches!(self.trade_mode, 1 | 3) {
            return 0;
        }
        let Some(market) = self.input.market.clone() else {
            return 0;
        };
        let category = u32::from(self.trade_mode == 3);
        let mut goods: Vec<StockedGood> = market.collect_category(category).cloned().collect();
        if self.trade_mode == 3 {
            self.sort_equipment(ui, &mut goods);
        } else {
            self.sort_by_name(ui, &mut goods);
        }
        goods
            .iter()
            .filter(|g| market.market.get(&g.good_id).is_some_and(|e| e.stock > 0))
            .filter(|g| self.trade_mode != 3 || g.filter_mode == self.mode)
            .nth(usize::try_from(self.selected_index).unwrap_or(usize::MAX))
            .map_or(0, |g| g.good_id)
    }

    /// What `GetMaxBuyCount` reads for `good`: the input's state and the
    /// partner inventory's filter.
    fn buy_limit_input(&self, ui: &Ui, good: u32) -> super::dealer_limits::BuyLimitInput {
        use super::dealer_limits::{BuyLimitInput, PackedLimit, reason};
        let input = &self.input;
        let market = input.market.as_deref();
        let entry = market
            .and_then(|m| m.market.get(&good))
            .filter(|_| good != 0)
            .map(|e| (e.stock, self.market_package_price(ui, good).cast_unsigned()));
        let stocked = market.and_then(|m| m.stocked.iter().find(|g| g.good_id == good));
        let arch_id = stocked.map_or(0, |g| g.arch_id);
        let volume = stocked
            .and_then(|g| g.equipment.as_ref())
            .map(|e| e.volume)
            .filter(|&v| v != 0.0);
        let partner_mode = self
            .inventory
            .and_then(|i| ui.widget::<NnInventory>(i))
            .map_or(self.mode, |i| i.mode);
        let nanobot = neuron_core::id::create_id(b"ge_s_repair_01");
        let battery = neuron_core::id::create_id(b"ge_s_battery_01");
        // The carried counts of the partner's list (`Inventory->Ship.Loadout`).
        let (partner, _) = self.partner_ship(ui);
        let carried = |arch: u32| carried_count(&partner, arch);
        let packed = input.packed_limits.and_then(|(nanobots, batteries)| {
            if arch_id == nanobot {
                Some(PackedLimit {
                    limit: nanobots,
                    carried: carried(nanobot),
                    reason: reason::NANOBOT_LIMIT,
                })
            } else if arch_id == battery {
                Some(PackedLimit {
                    limit: batteries,
                    carried: carried(battery),
                    reason: reason::SHIELD_BATTERY_LIMIT,
                })
            } else {
                None
            }
        });
        BuyLimitInput {
            ship_arch_id: input.ship_arch_id,
            entry,
            credits: input.credits.cast_unsigned(),
            hint_hardpoint: self
                .inventory
                .and_then(|i| ui.widget::<NnInventory>(i))
                .is_some_and(|p| p.hint_hardpoint.is_some()),
            volume,
            hold_size: input.hold_size,
            cargo_used: input.cargo_used,
            partner_mode,
            packed_good: arch_id == nanobot || arch_id == battery,
            packed,
            ammo: (input.max_player_ammo, carried(arch_id)),
        }
    }

    /// The partner's ship view's `FindHardpointForGood(good, first_match)`
    /// (the good's mount from the market's view; a good the list lacks
    /// has none). `None` also without a partner or a view, which the
    /// reference does not test.
    /// A dealer's partner's list (`Inventory->Ship.Loadout`, the partner
    /// not null-tested in the reference: none, an empty list) and ship.
    fn partner_ship(&self, ui: &Ui) -> (Vec<LoadoutRow>, u32) {
        self.inventory
            .and_then(|i| ui.widget::<NnInventory>(i))
            .map_or_else(Default::default, |p| {
                (p.ship_loadout.clone(), p.ship_arch_id)
            })
    }

    fn partner_find_hardpoint(&self, ui: &Ui, good: u32, first_match: bool) -> Option<Vec<u8>> {
        if good == 0 {
            return None;
        }
        let mount = self
            .input
            .market
            .as_deref()
            .and_then(|m| m.stocked.iter().find(|g| g.good_id == good))
            .map(|g| g.mount.clone())
            .unwrap_or_default();
        let partner = ui.widget::<NnInventory>(self.inventory?)?;
        let view = ui.widget::<ShipViewControl>(partner.ship_view?)?;
        view.hardpoints
            .find_for_good(&mount, first_match)
            .map(<[u8]>::to_vec)
    }

    /// The partner's hint (`+0x394`) refreshed: `FindHardpointForGood(the
    /// selected good, 0)` under this dealer's weapons and equipment filters,
    /// else empty.
    fn set_partner_hint(&self, ui: &mut Ui) {
        let good = self.selected_market_good(ui);
        let hint = if good != 0 && (self.mode == 0 || self.mode == 2) {
            self.partner_find_hardpoint(ui, good, false)
        } else {
            None
        };
        if let Some(partner) = self.inventory.and_then(|i| ui.widget_mut::<NnInventory>(i)) {
            partner.hint_hardpoint = hint;
        }
    }

    /// `GetMaxBuyCount`'s refresh of the partner's hint when it is empty,
    /// which it makes once the good is in stock and affordable.
    fn refresh_partner_hint(&self, ui: &mut Ui, limits: &super::dealer_limits::BuyLimitInput) {
        let Some((stock, price)) = limits.entry else {
            return;
        };
        let affordable = limits.credits.checked_div(price).unwrap_or(0).cast_signed();
        if limits.ship_arch_id == 0 || stock <= 0 || affordable <= 0 {
            return;
        }
        let empty = self
            .inventory
            .and_then(|i| ui.widget::<NnInventory>(i))
            .is_some_and(|p| p.hint_hardpoint.is_none());
        if empty {
            self.set_partner_hint(ui);
        }
    }

    /// `NN_Dealer::ShowErrorText(ids, arg)`: the error line shown and the
    /// buy, sell and quantity controls hidden; the line is the ids itself,
    /// or with an argument its string's `%d` filled.
    fn show_error_text(&self, ui: &mut Ui, ids: i32, arg: i32) {
        let c = self.dealer_controls;
        hide(ui, c.error_help, false);
        for control in [
            c.buy_text,
            c.buy_arrow,
            c.sell_text,
            c.sell_arrow,
            c.buy_sell_trade_button,
            c.quantity_prompt,
            c.quantity_slider,
            c.quantity_text,
            c.quantity_price,
            c.quantity_total,
            c.transfer_price_text,
            c.quantity_total_text,
            c.quantity_edit,
            c.plus_minus,
        ] {
            hide(ui, control, true);
        }
        if arg == 0 {
            prop(
                ui,
                c.error_help,
                Property::Other(0x1e, ids.cast_unsigned() as usize, 0),
            );
            return;
        }
        let format =
            super::arrival_text::ids_text(ui.catalogs.as_deref(), ids.cast_unsigned(), 0x1000);
        let text = super::ship_trader::format_number(&format, arg);
        prop(ui, c.error_help, Property::SetText(Some(&text)));
    }

    /// `NN_Dealer::SelectDealerRow`: `SelectRow` (the selected item at
    /// the first row's offset; row -1 back to the list's top), the quantity
    /// back to 1 on the slider and the edit box, a commodity dealer's
    /// partner on the cargo filter (`SetMode(4, false)`) and the partner's
    /// selection cleared; the partner's hint names the hardpoint the good
    /// would go on. The row's item goes on the ship model (`ShowItem`)
    /// before the partner's mode.
    fn select_dealer_row(&mut self, ui: &mut Ui, id: NodeId, row: i32) {
        if row == -1 {
            self.first_row = 0;
            prop(ui, self.inventory_scroll, Property::ScrollValue(0));
        }
        self.selected_index = self.first_row + row;
        self.field_988 = 1;
        let c = self.dealer_controls;
        prop(ui, c.quantity_slider, Property::ScrollValue(1));
        prop(
            ui,
            c.quantity_edit,
            Property::SetText(Some(&[u16::from(b'1')])),
        );
        let item = self.selected_loadout_item(ui);
        let flag = matches!(self.trade_mode, 2 | 3);
        let _ = self.show_item(ui, item.as_ref(), flag);
        if let Some(partner) = self.inventory {
            let commodity = self.trade_mode == 1;
            ui.lend(id, self, |ui| {
                let _ = with_window(ui, Some(partner), |w, ui, pid| {
                    if commodity && w.mode != 4 {
                        w.set_mode(ui, pid, 4, false);
                    }
                });
            });
            self.set_partner_hint(ui);
            ui.lend(id, self, |ui| {
                let _ = with_window(ui, Some(partner), |w, ui, pid| w.clear_selection(ui, pid));
            });
        }
    }

    /// The hover of a row's control (0x2c in, 0x2d out): the hovered item
    /// (`+0x3a8`, the first row's offset added) set or, leaving the hovered
    /// row, cleared; the row's button and view other than the sender get
    /// the same message. A control of no row changes nothing.
    fn row_hover(&mut self, ui: &mut Ui, msg: i32, from: NodeId) {
        let Some(row) = self.rows.iter().position(|r| {
            [r.button, r.view, r.good_deal, r.damage, r.toggle].contains(&Some(from))
        }) else {
            return;
        };
        let index = self.first_row + i32::try_from(row).unwrap_or(0);
        if msg == 0x2d {
            if self.hover_index == index {
                self.hover_index = -1;
            }
        } else {
            self.hover_index = index;
        }
        let Row { button, view, .. } = self.rows[row];
        for control in [button, view] {
            if control != Some(from) {
                prop(ui, control, Property::Other(msg, 0, 0));
            }
        }
    }

    /// A click (0x26, 0x1a): the close button closes the bar's panel
    /// (`NnMainButtonOnModalOpen`, whose close reaches `Close` through
    /// 0xEF02) and answers 1; a filter button sets the mode (`SetMode(mode,
    /// true)`; in the dealer the partner inventory follows its mode).
    /// Anything else answers 0.
    fn click(&mut self, ui: &mut Ui, id: NodeId, from: NodeId) -> isize {
        if self.close_button == Some(from) {
            ui.lend(id, self, super::main_button::on_modal_open);
            return 1;
        }
        // The trade-route button: under the commodity filter with a
        // selected item, the bar's panel closes and the trade routes of the
        // item's commodity open (`NN_CommodityByBase` with its archetype,
        // made by the client: [`crate::client::ClientRequest::OpenCommodityByBase`]).
        if self.trade_route_button == Some(from) {
            if self.mode == 4
                && self.selected_index != -1
                && let Some(item) = self.selected_loadout_item(ui)
            {
                let arch_id = item.view.arch_id;
                ui.lend(id, self, super::main_button::on_modal_open);
                ui.request(crate::client::ClientRequest::OpenCommodityByBase(arch_id));
            }
            return 1;
        }
        // The jettison panel's cancel and accept (`QuantityControl[4]`,
        // `[6]`): the panel hidden, and on accept the chosen quantity of
        // the selected unmounted item jettisoned.
        if !self.dealer_mode && self.quantity_controls[0].is_some() {
            if self.quantity_controls[4] == Some(from) {
                self.show_quantity_controls(ui, false);
                return 1;
            }
            if self.quantity_controls[6] == Some(from) {
                self.show_quantity_controls(ui, false);
                self.jettison_item(ui, self.field_93c);
                return 1;
            }
        }
        // The ship dealer's way back: the bar's panel closed and the
        // NavBar's ship dealer tab opened (`NavBarOpenButton(7)`).
        if self.dealer_mode && self.dealer_controls.back_to_ship_dealer == Some(from) {
            ui.lend(id, self, super::main_button::on_modal_open);
            crate::base::nav_services::request_open_button(ui, 7);
            return 1;
        }
        // The ship dealer's continue: without a ship of the player's the
        // panel closes; with the restore pending nothing; else `BuyShip`.
        if self.dealer_mode
            && self.dealer_controls.continue_button == Some(from)
            && self.inventory.is_some()
        {
            if self.input.ship_arch_id == 0 {
                ui.lend(id, self, super::main_button::on_modal_open);
                return 1;
            }
            if !self.field_98c {
                self.buy_ship(ui);
            }
            return 1;
        }
        // The dealer's buy button: a commodity dealer's selection bought
        // (`BuyFromDealer` on the partner, its hint cleared); the quantity
        // back to 1. The ship dealer's transfer: its selected item over to
        // the partner's ship, or the partner's back.
        if self.dealer_mode && self.dealer_controls.buy_sell_trade_button == Some(from) {
            if self.trade_mode == 2 {
                let take = self.selected_index != -1;
                if let Some(partner) = self.inventory {
                    ui.lend(id, self, |ui| {
                        let _ = with_window(ui, Some(partner), |w, ui, pid| {
                            if take {
                                w.take_dealer_selection(ui, pid);
                            } else {
                                w.give_selection_to_dealer(ui, pid);
                            }
                        });
                    });
                }
            } else if self.selected_index != -1 {
                self.buy_from_dealer(ui, id, self.field_988);
                if let Some(p) = self.inventory.and_then(|i| ui.widget_mut::<NnInventory>(i)) {
                    p.hint_hardpoint = None;
                }
            } else if let Some(partner) = self.inventory {
                // The partner's selected item sold.
                let count = self.field_988;
                ui.lend(id, self, |ui| {
                    let _ = with_window(ui, Some(partner), |w, ui, _| w.sell_selected(ui, count));
                });
            }
            self.field_988 = 1;
            let c = self.dealer_controls;
            prop(ui, c.quantity_slider, Property::ScrollValue(1));
            prop(
                ui,
                c.quantity_edit,
                Property::SetText(Some(&[u16::from(b'1')])),
            );
            return 1;
        }
        // A row's equip toggle: the row selected and its item's equip
        // state changed (`ToggleEquip`). The toggle tells its parent before
        // its state flips, so the state read is the one the row's fill set:
        // the item's equipped flag.
        if !self.dealer_mode
            && let Some(row) = self.rows.iter().position(|r| r.toggle == Some(from))
        {
            self.select_row(ui, id, i32::try_from(row).unwrap_or(0));
            if let Some(item) = self.selected_loadout_item(ui) {
                let state = i32::from(item.equipped);
                self.toggle_equip(ui, &item, state);
            }
        }
        // The player's inventory's rows: the first row whose button, view
        // or good-deal control it is selected (`SelectRow`), `+0x4e0`
        // cleared and the dealer's selection cleared.
        if !self.dealer_mode
            && let Some(row) = self
                .rows
                .iter()
                .position(|r| [r.button, r.view, r.good_deal].contains(&Some(from)))
        {
            self.select_row(ui, id, i32::try_from(row).unwrap_or(0));
            self.field_4e0 = false;
            if let Some(dealer) = self.dealer {
                ui.lend(id, self, |ui| {
                    let _ = with_window(ui, Some(dealer), |d, ui, did| d.clear_selection(ui, did));
                });
            }
        }
        // The dealer's rows: every row is tested (the reference does not
        // stop at the first match); a click on the row's button also
        // clears `+0x984`.
        if self.dealer_mode {
            for row in 0..ROWS {
                let r = self.rows[row];
                if ![r.button, r.view, r.good_deal].contains(&Some(from)) {
                    continue;
                }
                if r.button == Some(from) {
                    self.field_984 = false;
                }
                self.select_dealer_row(ui, id, i32::try_from(row).unwrap_or(0));
                self.field_4e0 = false;
                if let Some(partner) = self.inventory {
                    ui.lend(id, self, |ui| {
                        let _ = with_window(ui, Some(partner), |w, ui, pid| {
                            w.clear_selection(ui, pid);
                        });
                    });
                }
            }
        }
        if !self.dealer_mode && self.jettison_button == Some(from) {
            self.jettison_selected(ui);
            return 1;
        }
        // "View Ship Infocard": the list back at its top with nothing
        // selected, and the card shows the ship.
        if self.ship_info_button == Some(from) {
            if self.dealer_mode {
                self.select_dealer_row(ui, id, -1);
            } else {
                self.select_row(ui, id, -1);
            }
            self.field_4e0 = true;
            return 0;
        }
        let mode = [
            (self.filter_cargo_bay, 3),
            (self.filter_weapons, 0),
            (self.filter_equipment, 2),
            (self.filter_commodity, 4),
            (self.filter_ammo, 1),
        ]
        .into_iter()
        .find(|&(button, _)| button == Some(from))
        .map(|(_, mode)| mode);
        if let Some(mode) = mode {
            self.set_mode(ui, id, mode, true);
            if self.dealer_mode
                && let Some(partner) = self.inventory
            {
                // The dealer back in its node: the partner's mirror reaches it.
                let mode = self.mode;
                ui.lend(id, self, |ui| {
                    ui.with_widget(partner, (), |w, ui| {
                        if let Some(inventory) = w.as_any_mut().downcast_mut::<NnInventory>() {
                            inventory.set_mode(ui, partner, mode, true);
                        }
                    });
                });
            }
        }
        0
    }

    /// `SetMode`: the filter, the first row and the selection, mirrored on
    /// the dealer outside trade mode 1, and the ship view's mode.
    pub(crate) fn set_mode(&mut self, ui: &mut Ui, id: NodeId, mode: i32, propagate: bool) {
        self.mode = mode;
        // Without a dealer, the filter the next inventory opens with
        // (`G_NnInventoryLastMode`), which the client keeps.
        if self.dealer.is_none() && !self.dealer_mode && self.input.last_mode != mode {
            self.input.last_mode = mode;
            ui.request(crate::client::ClientRequest::InventoryLastMode(mode));
        }
        self.first_row = 0;
        self.selected_index = -1;
        self.update_filter_buttons(ui);
        self.show_quantity_controls(ui, false);
        prop(
            ui,
            self.inventory_scroll,
            Property::ScrollValue(self.first_row),
        );
        self.clear_selection(ui, id);
        prop(ui, self.inventory_scroll, Property::ScrollValue(0));
        if propagate && let Some(dealer) = self.dealer {
            let trade = self.dealer_trade_mode(ui);
            if trade.is_some_and(|t| t != 1) {
                let current = self.mode;
                ui.lend(id, self, |ui| {
                    let _ = with_window(ui, Some(dealer), |d, ui, did| {
                        d.set_mode(ui, did, current, true);
                        d.clear_selection(ui, did);
                    });
                });
            }
        }
        let view_mode = match mode {
            0 => Some(0),
            2 => Some(1),
            1 | 3..=5 => Some(2),
            _ => None,
        };
        if let Some(m) = view_mode {
            prop(ui, self.ship_view, Property::Other(0x4c, m, 0));
        }
    }

    /// A rich-text pane scrolled to the top, its content `list`.
    fn set_card(ui: &mut Ui, card: Option<NodeId>, list: &RenderDisplayList) {
        let Some(card) = card else { return };
        ui.with_widget(card, (), |w, ui| {
            if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                r.base.set_scroll_origin(ui, 0, 0);
                r.clear_content();
                r.append_content(list);
            }
        });
    }

    /// Style 0x9ca4 and the texts of `ids` (each non-zero).
    fn card_list(ui: &Ui, ids: &[i32]) -> RenderDisplayList {
        let mut list = RenderDisplayList::new();
        list.push(RdlNode::Style(CARD_STYLE));
        if let Some(c) = ui.catalogs.clone() {
            for &i in ids {
                if i != 0 {
                    let _ = load_ids(&mut list, &c, i.cast_unsigned());
                }
            }
        }
        list
    }

    /// `ShowInfoCard(arch, 0)` with the archetype's card texts in the
    /// window's mode (ship or item), which the window asks the client for
    /// ([`crate::client::ClientRequest::InfoCardTexts`]) and shows when
    /// they have come ([`set_card_texts`]); archetype 0 needs none. The
    /// reference builds the card's texts each time its archetype changes
    /// (the trade report over the visit map as it is then), so a change to
    /// an archetype asks for its texts afresh; the card shown stays until
    /// the next change.
    fn show_item_card(&mut self, ui: &mut Ui, arch: u32) {
        if arch == 0 {
            self.card_pending = None;
            self.show_info_card(ui, 0, 0, InfoCardTexts::default());
            return;
        }
        let key = (arch, self.field_4e0);
        if self.field_4e8 == arch.cast_signed() && self.card_pending.is_none() {
            return;
        }
        if self.card_pending != Some(key) {
            self.card_texts.remove(&key);
            self.card_asked.remove(&key);
            self.card_pending = Some(key);
        }
        if let Some(texts) = self.card_texts.get(&key).cloned() {
            self.card_pending = None;
            self.show_info_card(ui, arch, 0, texts);
            return;
        }
        if let Some(window) = self.own_id
            && self.card_asked.insert(key)
        {
            ui.request(crate::client::ClientRequest::InfoCardTexts {
                window,
                arch,
                ship: self.field_4e0,
            });
        }
    }

    /// `ShowInfoCard(arch, ids)`, the paths the port has: nothing while
    /// the quantity panel shows; archetype 0 shows the text `ids` alone
    /// (or forgets it for 0); another archetype is shown once: in ship
    /// mode a dealer's three panes, otherwise the name label and the card
    /// (the first and second texts), the own window's title 0x387 (ship
    /// mode) or 0x388. The item mode's stat panes and table
    /// (`BuildDealerEquipmentStatText`), or next to a dealer a commodity's
    /// trade report (`AppendCommodityTradeReport`).
    pub(crate) fn show_info_card(
        &mut self,
        ui: &mut Ui,
        arch: u32,
        ids: u32,
        texts: InfoCardTexts,
    ) {
        if self.quantity_controls[0]
            .and_then(|q| ui.node(q))
            .is_some_and(|n| n.flags & VISIBLE != 0)
        {
            return;
        }
        if self.info_card_info.is_none()
            && let Some(card) = self
                .dealer
                .and_then(|d| ui.widget::<NnInventory>(d))
                .and_then(|d| d.info_card_info)
        {
            self.info_card_info = Some(card);
        }
        let reset_partners = |this: &Self, ui: &mut Ui| {
            let inventory = this.inventory.filter(|_| this.dealer_mode);
            for partner in [this.dealer, inventory].into_iter().flatten() {
                if let Some(p) = ui.widget_mut::<NnInventory>(partner) {
                    p.field_4e8 = 0;
                    p.field_4ec = 0;
                }
            }
        };
        if arch == 0 {
            self.field_4e8 = 0;
            self.field_4e1 = false;
            reset_partners(self, ui);
            if ids == 0 {
                self.field_4ec = 0;
                return;
            }
            if self.field_4ec == ids.cast_signed() {
                return;
            }
            self.field_4ec = ids.cast_signed();
            let list = Self::card_list(ui, &[ids.cast_signed()]);
            if self.info_card_facts.is_some() {
                for pane in [
                    self.info_card_facts,
                    self.info_card_stats,
                    self.info_card_values,
                ] {
                    flags_and(ui, pane, 0xfc);
                }
                flags_or(ui, self.info_card_info, ACTIVE | VISIBLE);
            } else {
                prop(ui, self.info_card_title, Property::Other(0x1e, 0x388, 0));
            }
            Self::set_card(ui, self.info_card_info, &list);
            return;
        }
        if self.field_4e8 == arch.cast_signed() {
            return;
        }
        self.field_4e8 = arch.cast_signed();
        self.field_4ec = 0;
        reset_partners(self, ui);
        if self.field_4e0
            && texts.ship
            && (self.dealer_mode || self.dealer.is_some())
            && self.info_card_facts.is_some()
        {
            for pane in [
                self.info_card_facts,
                self.info_card_stats,
                self.info_card_values,
            ] {
                flags_or(ui, pane, ACTIVE | VISIBLE);
            }
            flags_and(ui, self.info_card_info, 0xfc);
            let facts = Self::card_list(ui, &[texts.ids_first]);
            Self::set_card(ui, self.info_card_facts, &facts);
            let stats = Self::card_list(ui, &[texts.ship_panes[0]]);
            Self::set_card(ui, self.info_card_stats, &stats);
            let values = Self::card_list(ui, &[texts.ship_panes[1]]);
            Self::set_card(ui, self.info_card_values, &values);
            return;
        }
        prop(
            ui,
            self.info_card_name,
            Property::Other(0x1e, texts.ids_name.cast_unsigned() as usize, 0),
        );
        if self.info_card_info.is_none() {
            return;
        }
        let mut list = Self::card_list(ui, &[texts.ids_first, texts.ids_second]);
        let catalogs = ui.catalogs.clone().unwrap_or_default();
        if !self.field_4e0 && self.info_card_facts.is_some() && texts.stats.has_table() {
            // The panes: the card in the first, the stat labels under the
            // header (style 0xf64, IDS 0x6e1) in the second, the values in
            // the third.
            for pane in [
                self.info_card_facts,
                self.info_card_stats,
                self.info_card_values,
            ] {
                flags_or(ui, pane, ACTIVE | VISIBLE);
            }
            flags_and(ui, self.info_card_info, 0xfc);
            Self::set_card(ui, self.info_card_facts, &list);
            let newline = [u16::from(b'\n')];
            let mut labels = RenderDisplayList::new();
            labels.push(RdlNode::Style(STATS_HEADER_STYLE));
            let _ = load_ids(&mut labels, &catalogs, STATS_HEADER_IDS);
            append_text_maybe_markup(&mut labels, &newline, false);
            labels.push(RdlNode::Style(CARD_STYLE));
            let mut values = RenderDisplayList::new();
            values.push(RdlNode::Style(CARD_STYLE));
            append_text_maybe_markup(&mut values, &newline, false);
            equip_stats::append(&mut labels, &catalogs, &texts.stats, true, false);
            equip_stats::append(&mut values, &catalogs, &texts.stats, false, true);
            Self::set_card(ui, self.info_card_stats, &labels);
            Self::set_card(ui, self.info_card_values, &values);
            return;
        }
        if self.info_card_facts.is_some() {
            for pane in [
                self.info_card_facts,
                self.info_card_stats,
                self.info_card_values,
            ] {
                flags_and(ui, pane, 0xfc);
            }
            flags_or(ui, self.info_card_info, ACTIVE | VISIBLE);
        } else {
            let title = if self.field_4e0 { 0x387 } else { 0x388 };
            prop(ui, self.info_card_title, Property::Other(0x1e, title, 0));
        }
        // A dealer's commodity trade report (`AppendCommodityTradeReport`),
        // else the item mode's table under the card.
        if let Some(lines) = texts
            .trade_report
            .as_ref()
            .filter(|_| self.dealer_mode || self.dealer.is_some())
        {
            for line in lines {
                append_text_maybe_markup(&mut list, line, false);
            }
        } else if !self.field_4e0 {
            equip_stats::append(&mut list, &catalogs, &texts.stats, true, true);
        }
        Self::set_card(ui, self.info_card_info, &list);
    }

    /// The jettison button's state at the list refresh: a selected item
    /// that is not mounted, not a mission item and lootable, and no
    /// jettison's pause (`+0x914`).
    fn jettison_enabled(&self, ui: &Ui) -> bool {
        self.selected_index != -1
            && self.field_914.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
            && self.selected_loadout_item(ui).is_some_and(|item| {
                !item.equipped
                    && !item.mission
                    && item.view.equipment.as_ref().is_some_and(|e| e.lootable)
            })
    }

    /// `JettisonSelected`: with a selected item that is not mounted, the
    /// quantity starts at 1 of its count; more than one asks for the
    /// quantity (the panel shown, the slider over 1..count at 1, the edit
    /// at 1), a single one goes at once.
    fn jettison_selected(&mut self, ui: &mut Ui) {
        if self.selected_index == -1 {
            return;
        }
        let Some(item) = self.selected_loadout_item(ui) else {
            return;
        };
        if item.equipped {
            return;
        }
        self.field_93c = 1;
        self.field_940 = item.count;
        if self.field_940 != 1 {
            self.show_quantity_controls(ui, true);
            prop(
                ui,
                self.quantity_controls[1],
                Property::ScrollRange(1, self.field_940),
            );
            prop(
                ui,
                self.quantity_controls[1],
                Property::ScrollValue(self.field_93c),
            );
            let digits: Vec<u16> = self.field_93c.to_string().encode_utf16().collect();
            prop(
                ui,
                self.quantity_controls[3],
                Property::SetText(Some(&digits)),
            );
            return;
        }
        self.show_quantity_controls(ui, false);
        self.jettison_item(ui, self.field_93c);
    }

    /// The jettison itself (`IObjAffect` slot 14 on the player's ship,
    /// `JettisonCargo(item, count, connection)`): with the selected item not
    /// mounted, asked of the client ([`crate::client::ClientRequest::Jettison`],
    /// which needs the player's ship), the jettison's pause (`+0x914`) at
    /// 1 s and the "cargo_jettisoned" voice.
    fn jettison_item(&mut self, ui: &mut Ui, count: i32) {
        if self.selected_index == -1 {
            return;
        }
        let Some(item) = self.selected_loadout_item(ui) else {
            return;
        };
        if item.equipped {
            return;
        }
        ui.request(crate::client::ClientRequest::Jettison {
            item_id: item.id,
            count,
        });
        self.field_914 = 1.0;
    }

    /// `ShowQuantityControls(show)`: the jettison panel shown or hidden,
    /// the own window's info card and title the other way.
    pub(crate) fn show_quantity_controls(&self, ui: &mut Ui, show: bool) {
        if self.quantity_controls[0].is_none() {
            return;
        }
        for c in self.quantity_controls {
            if show {
                flags_or(ui, c, ACTIVE | VISIBLE);
            } else {
                flags_and(ui, c, 0xfc);
            }
        }
        if self.info_card_info.is_none() || self.info_card_title.is_none() {
            return;
        }
        if show {
            flags_and(ui, self.info_card_info, 0xfc);
            flags_and(ui, self.info_card_title, 0xfc);
        } else {
            flags_or(ui, self.info_card_info, ACTIVE | VISIBLE);
            flags_or(ui, self.info_card_title, ACTIVE | VISIBLE);
        }
    }

    /// `ClearSelection`: no selected item, the ship model's selection
    /// cleared (`ShowItem(nullptr, 0, 5)`) and the dealer's `+0x4e8` and
    /// `+0x4ec` reset.
    fn clear_selection(&mut self, ui: &mut Ui, id: NodeId) {
        self.selected_index = -1;
        let _ = self.show_item(ui, None, false);
        self.show_quantity_controls(ui, false);
        if let Some(dealer) = self.dealer {
            if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
                d.field_4e8 = 0;
                d.field_4ec = 0;
            } else {
                ui.lend(id, self, |ui| {
                    let _ = with_window(ui, Some(dealer), |d, _, _| {
                        d.field_4e8 = 0;
                        d.field_4ec = 0;
                    });
                });
            }
        }
    }

    // ---- the list -----------------------------------------------------------

    /// `FInventoryShipModel::SortFrom` over the player's list: commodities
    /// with a name (a ship view, filter 4, an archetype, not a mission
    /// item) by `_wcsicmp`, a named record after an unnamed one; the rest
    /// with the unusable last, then the mission items first, then by
    /// class, then by archetype id. A bubble sort that swaps whole records
    /// until a pass swaps nothing. A weapon or equipment is usable with a
    /// hardpoint of the ship view that takes it, ammunition with a
    /// launcher in the list.
    fn sorted_loadout(&self, ui: &Ui, source: &[LoadoutRow]) -> Vec<LoadoutRow> {
        struct Record {
            row: LoadoutRow,
            usable: bool,
            name: Option<Vec<u16>>,
        }
        let view = self.ship_view.is_some();
        let mut records: Vec<Record> = source
            .iter()
            .map(|row| {
                let filter = row.view.filter_mode;
                let tested = row.view.arch_good.is_some() && view;
                let usable = if tested && (filter == 0 || filter == 2) {
                    self.view_has_hardpoint(ui, &row.view, true)
                } else if tested && filter == 1 {
                    row.has_launcher
                } else {
                    true
                };
                let name = row
                    .view
                    .equipment
                    .as_ref()
                    .filter(|_| view && filter == 4 && !row.mission)
                    .map(|e| ids_text(ui.catalogs.as_deref(), e.ids_name.cast_unsigned(), 0x40));
                Record {
                    row: row.clone(),
                    usable,
                    name,
                }
            })
            .collect();
        loop {
            let mut sorted = true;
            for i in 0..records.len().saturating_sub(1) {
                let (a, b) = (&records[i], &records[i + 1]);
                let swap = match (&a.name, &b.name) {
                    (Some(_), None) => true,
                    (Some(x), Some(y)) => wcsicmp(x, y) == std::cmp::Ordering::Greater,
                    (None, Some(_)) => false,
                    (None, None) => {
                        if !a.usable && b.usable {
                            true
                        } else if a.usable == b.usable {
                            if !a.row.mission && b.row.mission {
                                true
                            } else if a.row.mission == b.row.mission {
                                let class = |r: &Record| {
                                    r.row.view.equipment.as_ref().map_or(0, |e| e.class_type)
                                };
                                class(a) > class(b)
                                    || (class(a) == class(b)
                                        && a.row.view.arch_id > b.row.view.arch_id)
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    }
                };
                if swap {
                    records.swap(i, i + 1);
                    sorted = false;
                }
            }
            if sorted {
                break;
            }
        }
        records.into_iter().map(|r| r.row).collect()
    }

    /// `RefreshItemList`'s rows of the player's list, with a ship
    /// (`LoadShip` keeps no loadout without one): the ship view's hardpoint
    /// rows, then each item (an equipped weapon or equipment is the
    /// hardpoint rows') with its market price (a commodity's, else times its
    /// health; the used-goods rate for a non-commodity, non-combinable good
    /// of the saved list in a base that buys and sells it), its health,
    /// its equip toggle and its usable test; then a row for each launcher's
    /// projectile the list does not carry, once each.
    fn fill_loadout_rows(&mut self, ui: &mut Ui, counter: &mut i32) {
        self.focus_row = None;
        self.card_choice = None;
        self.field_910 = 0;
        // The item of the row under the mouse (`Hovered`).
        let mut hovered: Option<LoadoutRow> = None;
        let hover_index = self.hover_index;
        // A ship dealer lists its package's loadout, every filter at once.
        let all_modes = self.dealer_mode && self.trade_mode == 2;
        if (self.dealer_mode && !all_modes) || self.ship_arch_id == 0 {
            return;
        }
        let rows = self.ship_loadout.clone();
        let market = self.input.market.clone();
        // The ship dealer prices its partner's saved items at the
        // used-goods rate, whatever the market's transaction type.
        let partner_saved: Vec<u16> = if all_modes {
            self.inventory
                .and_then(|i| ui.widget::<NnInventory>(i))
                .map(|i| i.saved_ids.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // The ship view's hardpoint rows first, empty ones too: group 1's
        // under the equipment filter, the others under the weapons
        // filter; each the list's item on that hardpoint, at its market
        // price times its health (the used-goods rate as below).
        // (A dealer has no hardpoint rows.)
        let list = if self.dealer_mode {
            Vec::new()
        } else {
            self.ship_view
                .and_then(|v| ui.widget::<ShipViewControl>(v))
                .map(|v| v.hardpoints.list().to_vec())
                .unwrap_or_default()
        };
        for entry in &list {
            let row_mode = if entry.group == 1 { 2 } else { 0 };
            let item = rows.iter().find(|r| {
                r.hardpoint
                    .as_deref()
                    .is_some_and(|h| h.eq_ignore_ascii_case(&entry.name))
            });
            if row_mode == self.mode && *counter == hover_index && hovered.is_none() {
                hovered = item.cloned();
            }
            if item.is_some_and(|r| self.focus_item == Some(r.id)) {
                self.focus_row = Some(*counter);
            }
            let empty = StockedGood::default();
            let (view, args) = match item {
                Some(row) => {
                    let mut price = 0;
                    if let (Some(good), Some(m)) = (row.view.arch_good.as_ref(), market.as_deref())
                    {
                        let kind = client_market::transaction_type(&m.market, good.id);
                        if kind == 0 || kind == 1 {
                            let unit = client_market::price(&m.market, good.id);
                            price = trunc_to_i32(f64::from(unit) * f64::from(row.health));
                            if kind == 0 && !good.combinable && self.saved_ids.contains(&row.id) {
                                price = trunc_to_i32(
                                    f64::from(price) * 0.300_000_011_920_928_96
                                        + 0.499_989_986_419_677_73,
                                );
                            }
                        }
                    }
                    (
                        &row.view,
                        RowArgs {
                            price,
                            health: trunc_to_i32(f64::from(row.health) * 100.0),
                            show_toggle: true,
                            equipped: true,
                            mission: row.mission,
                            usable: true,
                            empty_ids: entry.ids.cast_signed(),
                            always_show_count: false,
                        },
                    )
                }
                None => (
                    &empty,
                    RowArgs {
                        usable: true,
                        empty_ids: entry.ids.cast_signed(),
                        ..RowArgs::default()
                    },
                ),
            };
            let arch = item.map(|r| r.view.arch_id);
            if self.fill_item_row(ui, counter, view, row_mode, 1, args)
                && self.card_choice.is_none()
            {
                // An empty hardpoint keeps its class.
                self.card_choice =
                    Some(arch.map_or(CardChoice::HpClass(entry.class), CardChoice::Arch));
            }
        }
        for row in &rows {
            let good = row.view.arch_good.as_ref();
            let filter = row.view.filter_mode;
            let mut price = 0;
            if let (Some(good), Some(m)) = (good, market.as_deref()) {
                let kind = client_market::transaction_type(&m.market, good.id);
                if kind == 0 || kind == 1 {
                    let unit = client_market::price(&m.market, good.id);
                    price = if filter == 4 {
                        trunc_to_i32(f64::from(unit))
                    } else {
                        trunc_to_i32(f64::from(unit) * f64::from(row.health))
                    };
                    let used = (kind == 0
                        && filter != 4
                        && !good.combinable
                        && self.saved_ids.contains(&row.id))
                        || (all_modes
                            && filter != 4
                            && !good.combinable
                            && partner_saved.contains(&row.id));
                    if used {
                        price = trunc_to_i32(
                            f64::from(price) * 0.300_000_011_920_928_96 + 0.499_989_986_419_677_73,
                        );
                    }
                }
            }
            let health = trunc_to_i32(f64::from(row.health) * 100.0);
            let toggle = good.is_some() && filter != 1 && filter != 4;
            let equipped = toggle && row.equipped;
            let filter = if all_modes { -1 } else { filter };
            if (filter == 0 || filter == 2) && equipped {
                continue;
            }
            if self.focus_item == Some(row.id) {
                self.focus_row = Some(*counter);
            }
            let usable = if !equipped
                && !self.dealer_mode
                && good.is_some()
                && (self.mode == 0 || self.mode == 2)
            {
                self.view_has_hardpoint(ui, &row.view, true)
            } else if self.mode == 1 {
                row.has_launcher
            } else {
                true
            };
            if (all_modes || filter == self.mode) && *counter == hover_index && hovered.is_none() {
                hovered = Some(row.clone());
            }
            let selected = self.fill_item_row(
                ui,
                counter,
                &row.view,
                filter,
                row.count,
                RowArgs {
                    price,
                    health,
                    show_toggle: toggle,
                    equipped,
                    mission: row.mission,
                    usable,
                    ..RowArgs::default()
                },
            );
            if selected && self.card_choice.is_none() {
                self.card_choice = Some(CardChoice::Arch(row.view.arch_id));
            }
        }
        let mut listed: Vec<u32> = Vec::new();
        for row in &rows {
            let Some(ammo) = row.ammo else {
                continue;
            };
            if find_matching_cargo(&self.ship_loadout, ammo).is_some() || listed.contains(&ammo) {
                continue;
            }
            let Some(view) = self.input.ammo_views.get(&ammo).cloned() else {
                continue;
            };
            // The missing ammunition's row stands for its launcher.
            if (all_modes || self.mode == 1) && *counter == hover_index && hovered.is_none() {
                hovered = Some(row.clone());
            }
            let selected = self.fill_item_row(
                ui,
                counter,
                &view,
                1,
                0,
                RowArgs {
                    health: 100,
                    always_show_count: true,
                    ..RowArgs::default()
                },
            );
            // Selecting it selects a stand-in item of that ammunition.
            if selected && self.card_choice.is_none() {
                self.card_choice = Some(CardChoice::Arch(ammo));
            }
            listed.push(ammo);
        }
        // The hold the hovered item takes, none for a mounted weapon or
        // equipment and everything on a dealer.
        if let Some(item) = hovered
            && !(matches!(self.mode, 0 | 2) && (self.dealer_mode || item.equipped))
        {
            let volume = cargo_occupied_by(&item);
            self.field_910 = trunc_to_i32(volume);
        }
    }

    /// `RefreshItemList` over the ship model's loadout. Without a ship the
    /// loadout is empty (`LoadShip` keeps nothing), so the list has no row:
    /// the credits, the rows hidden, the scroll range, the info card.
    fn refresh_item_list(&mut self, ui: &mut Ui) {
        if let Some(cash) = self.player_cash {
            let text = format_grouped_number(ui, self.input.credits, IDS_CREDITS);
            ui.property(cash, Property::SetText(Some(&text)));
        }
        let mut counter = 0;
        self.fill_loadout_rows(ui, &mut counter);
        self.field_4e6 = false;
        self.update_row_visibility(ui, counter);
        // The jettison button (out of a base) needs a selected item that is
        // not mounted, not a mission item and lootable, and no jettison's
        // pause (`+0x914`); the ammo stand-in of an empty ammo row is no
        // item of the list, so it disables the button as the reference's
        // `&+0x94c` test does.
        if self.jettison_button.is_some() {
            let enabled = self.jettison_enabled(ui);
            prop(ui, self.jettison_button, Property::Inactive(!enabled));
        }
        // The ship's damage bar comes with the jettison button.
        if counter != self.row_count {
            self.selected_index = self.focus_row.unwrap_or(-1);
            prop(
                ui,
                self.inventory_scroll,
                Property::ScrollRange(0, counter - 1),
            );
            // The focused row stays on the page (unsigned compares).
            if let Some(focus) = self.focus_row {
                if focus.cast_unsigned() > (self.first_row + 4).cast_unsigned() {
                    self.first_row = focus - 4;
                }
                if self.first_row.cast_unsigned() > focus.cast_unsigned() {
                    self.first_row = focus;
                }
                prop(
                    ui,
                    self.inventory_scroll,
                    Property::ScrollValue(self.first_row),
                );
            }
            if self.first_row != 0 && (self.first_row + 5).cast_unsigned() > counter.cast_unsigned()
            {
                self.first_row = if counter.cast_unsigned() > 5 {
                    counter - 5
                } else {
                    0
                };
                prop(
                    ui,
                    self.inventory_scroll,
                    Property::ScrollValue(self.first_row),
                );
            }
            self.row_count = counter;
            self.refresh_item_list(ui);
        }
        let dealer_selected = self
            .dealer
            .and_then(|d| ui.widget::<NnInventory>(d))
            .map(|d| d.selected_index);
        if self.selected_index != -1 || dealer_selected.is_some_and(|s| s != -1) {
            self.field_4e0 = false;
            if let Some(d) = self.dealer.and_then(|d| ui.widget_mut::<NnInventory>(d)) {
                d.field_4e0 = false;
            }
            if self.dealer_mode
                && let Some(i) = self.inventory.and_then(|i| ui.widget_mut::<NnInventory>(i))
            {
                i.field_4e0 = false;
            }
        }
        if !self.dealer_mode && self.dealer.is_none() && self.selected_index == -1 {
            self.field_4e0 = true;
        }
        let all_modes = self.dealer_mode && self.trade_mode == 2;
        if self.field_4e0 {
            self.show_item_card(ui, self.ship_arch_id);
        } else if !all_modes && self.selected_index != -1 {
            match self.card_choice {
                Some(CardChoice::HpClass(class)) => {
                    let ids = usize::try_from(class)
                        .ok()
                        .and_then(|c| HP_CLASS_INFO_IDS.get(c))
                        .copied()
                        .unwrap_or(0);
                    self.show_info_card(ui, 0, ids, InfoCardTexts::default());
                }
                Some(CardChoice::Arch(arch)) => self.show_item_card(ui, arch),
                None => self.show_info_card(ui, 0, 0, InfoCardTexts::default()),
            }
        } else if self.selected_index == -1 && dealer_selected == Some(-1) {
            if self.dealer_trade_mode(ui) == Some(2) {
                // The ship dealer's card with nothing chosen (ids 0x487).
                self.show_info_card(ui, 0, 0x487, InfoCardTexts::default());
            } else {
                self.clear_info_card(ui);
            }
        }
        // The focus request is spent.
        self.focus_item = None;
    }

    /// `ClearInfoCard`: the dealer's card and panes scrolled back and
    /// emptied.
    fn clear_info_card(&mut self, ui: &mut Ui) {
        let mut cards = Vec::new();
        if self.dealer_mode {
            cards.push(self.info_card_info);
        }
        if let Some(d) = self.dealer.and_then(|d| ui.widget::<NnInventory>(d)) {
            cards.push(d.info_card_info);
        }
        if self.info_card_facts.is_some() {
            cards.extend([
                self.info_card_facts,
                self.info_card_stats,
                self.info_card_values,
            ]);
        }
        for card in cards.into_iter().flatten() {
            ui.with_widget(card, (), |w, ui| {
                if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    r.base.set_scroll_origin(ui, 0, 0);
                    r.clear_content();
                }
            });
        }
        self.field_4e8 = 0;
        if let Some(d) = self.dealer.and_then(|d| ui.widget_mut::<NnInventory>(d)) {
            d.field_4e8 = 0;
        }
    }

    /// `UpdateRowVisibility`: the rows past the list hidden, the price
    /// columns where no price applies, the equip toggles, the item trio.
    pub(crate) fn update_row_visibility(&self, ui: &mut Ui, count: i32) {
        let hide_all = self.dealer_mode && self.field_98c;
        let dealer = self
            .dealer
            .and_then(|d| ui.widget::<NnInventory>(d).map(|w| (d, w.trade_mode)));
        let dealer_hidden =
            dealer.is_some_and(|(d, _)| ui.node(d).is_some_and(|n| n.flags & VISIBLE == 0));
        let mut no_price = true;
        if let Some((_, trade)) = dealer {
            if (trade == 3 && self.mode != 4) || (trade == 1 && self.mode == 4) {
                no_price = false;
            }
            if trade == 2 {
                no_price = false;
            }
        }
        if self.dealer_mode {
            no_price = false;
        }
        for (r, row) in self.rows.iter().enumerate() {
            let hidden =
                (self.first_row + r as i32).cast_unsigned() >= count.cast_unsigned() || hide_all;
            let hide_price = hidden || dealer_hidden || no_price;
            hide(ui, row.name, hidden);
            hide(ui, row.price, hide_price);
            if hidden {
                hide(ui, row.quantity, true);
            }
            hide(ui, row.good_deal, hide_price);
            hide(ui, row.damage, hidden);
            hide(ui, row.mission_text, hidden);
            if row.toggle.is_some() {
                if hidden || self.mode == 4 || self.mode == 1 {
                    hide(ui, row.toggle, true);
                }
                if self.dealer_mode {
                    if self.trade_mode != 2 {
                        prop(ui, row.toggle, Property::Inactive(true));
                    }
                } else if !self.input.docked() {
                    prop(ui, row.toggle, Property::Inactive(true));
                }
            }
            if row.view.is_some() && row.button.is_some() && row.mesh.is_some() {
                hide(ui, row.button, false);
                hide(ui, row.mesh, hidden);
                hide(ui, row.view, false);
                prop(ui, row.view, Property::Inactive(hidden));
                prop(ui, row.button, Property::Inactive(hidden));
                if hidden {
                    prop(ui, row.view, Property::ToolTip(0));
                    prop(ui, row.button, Property::ToolTip(0));
                }
            }
        }
        // The own window's trade-route pair: shown for a selected commodity
        // that no mission gave, not by the scanner (slot 46) and not beside
        // the jettison's quantity panel.
        if self.trade_route_button.is_some() && self.trade_route_text.is_some() {
            let quantity_shown = self.quantity_controls[0]
                .and_then(|q| ui.node(q))
                .is_some_and(|n| n.flags & VISIBLE != 0);
            let mission = self
                .selected_loadout_item(ui)
                .is_some_and(|item| item.mission);
            let show = self.mode == 4
                && self.selected_index != -1
                && !mission
                && !self.no_trade_route
                && !quantity_shown;
            hide(ui, self.trade_route_button, !show);
            hide(ui, self.trade_route_text, !show);
        }
    }

    /// `FillItemRow` for a market entry (health 0, no toggle, not
    /// equipped, no mission, no empty-hardpoint text, the count not forced):
    /// the row on the page filled, the counter advanced; whether the entry
    /// is the selected one.
    #[allow(clippy::too_many_arguments)]
    fn fill_market_row(
        &mut self,
        ui: &mut Ui,
        counter: &mut i32,
        good: &StockedGood,
        filter: i32,
        count: i32,
        price: i32,
        usable: bool,
    ) -> bool {
        self.fill_item_row(
            ui,
            counter,
            good,
            filter,
            count,
            RowArgs {
                price,
                usable,
                ..RowArgs::default()
            },
        )
    }

    /// `FillItemRow(counter, arch, filter, count, price, health, toggle,
    /// equipped, mission, usable, empty_ids, hp_class, always_count)`: an
    /// entry of the filter's mode counted, and filled when on the page (the
    /// name, with the class number of the weapons and equipment filters;
    /// the count; the price, none for a mission item; the mission marker;
    /// the damage bar; the equip toggle; the good-deal marker; the icon;
    /// the grey of an unusable row). `good` is the archetype's view
    /// (`GetEquipment`, `find_by_archetype`); an archetype 0 row shows the
    /// empty-hardpoint text. An unequipped good in the weapons and
    /// equipment filters shows its toggle only with a free hardpoint for it
    /// on the window's ship view.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn fill_item_row(
        &mut self,
        ui: &mut Ui,
        counter: &mut i32,
        good: &StockedGood,
        filter: i32,
        count: i32,
        args: RowArgs,
    ) -> bool {
        let arch_id = good.arch_id;
        if arch_id == 0 && args.empty_ids == 0 {
            return false;
        }
        let mut transfer = (self.dealer_mode || self.dealer.is_some()) && self.transfer.complete();
        if filter != self.mode && filter != -1 {
            return false;
        }
        let selected = *counter == self.selected_index;
        if !selected {
            transfer = false;
        }
        if arch_id == 0 {
            transfer = false;
            if selected {
                match self.dealer.and_then(|d| ui.widget_mut::<NnInventory>(d)) {
                    Some(d) => d.transfer_arch = 0,
                    None => self.transfer_arch = 0,
                }
            }
        } else if transfer {
            if let Some(d) = self.dealer.and_then(|d| ui.widget_mut::<NnInventory>(d)) {
                d.transfer_arch = arch_id;
                d.transfer_count = count;
                d.transfer_price = args.price;
            } else {
                self.transfer_count = count;
                self.transfer_arch = arch_id;
                self.transfer_price = args.price;
            }
        }
        let arch_good = if arch_id == 0 {
            None
        } else {
            good.arch_good.clone()
        };
        if arch_good.is_none() && args.empty_ids == 0 {
            return false;
        }
        let nanobot = neuron_core::id::create_id(b"ge_s_repair_01");
        let battery = neuron_core::id::create_id(b"ge_s_battery_01");
        let row = (*counter - self.first_row).cast_unsigned() as usize;
        if row < ROWS {
            let r = self.rows[row];
            let selected_flag = usize::from(selected);
            if let Some(name) = r.name {
                if arch_id == 0 {
                    if args.empty_ids != 0 {
                        ui.property(name, Property::Other(0x1e, 0x38a, 0));
                    }
                } else {
                    match &good.equipment {
                        None => {
                            ui.property(name, Property::Other(0x1e, 0, 0));
                        }
                        Some(equipment) => {
                            let class = if self.mode == 0 || self.mode == 2 {
                                equipment.class_number
                            } else {
                                0
                            };
                            if class != 0 {
                                let mut caption = Self::catalog_text(
                                    ui,
                                    equipment.ids_name.cast_unsigned(),
                                    SCRATCH_CHARS,
                                );
                                caption.extend(Self::catalog_text(ui, 0x3df, SCRATCH_CHARS));
                                caption.extend(class.to_string().encode_utf16());
                                caption.extend(Self::catalog_text(ui, 0x3e0, SCRATCH_CHARS));
                                caption.truncate(SCRATCH_CHARS - 1);
                                ui.property(name, Property::SetText(Some(&caption)));
                                if transfer {
                                    prop(ui, self.transfer.name, Property::SetText(Some(&caption)));
                                }
                            } else {
                                let ids = equipment.ids_name.cast_unsigned() as usize;
                                ui.property(name, Property::Other(0x1e, ids, 0));
                                if transfer {
                                    prop(ui, self.transfer.name, Property::Other(0x1e, ids, 0));
                                }
                            }
                        }
                    }
                }
                ui.property(name, Property::Other(0xc, selected_flag, 0));
            }
            if let Some(quantity) = r.quantity {
                let force_zero = self.dealer_mode
                    && (self.trade_mode != 2 || arch_good.as_ref().is_some_and(|g| !g.combinable));
                let (shown, show_count) = if force_zero {
                    (0, args.always_show_count)
                } else {
                    (count, count > 0 || args.always_show_count)
                };
                if show_count {
                    let digits: Vec<u16> = shown.to_string().encode_utf16().collect();
                    ui.property(quantity, Property::SetText(Some(&digits)));
                    ui.property(quantity, Property::Other(0xc, selected_flag, 0));
                    ui.property(quantity, Property::Hidden(false));
                } else {
                    ui.property(quantity, Property::SetText(Some(&[])));
                }
                if self.mode == 3 {
                    let on = !(arch_id == nanobot || arch_id == battery || self.dealer_mode);
                    ui.property(quantity, Property::Hidden(on));
                }
                if args.empty_ids != 0 {
                    ui.property(
                        quantity,
                        Property::Other(0x1e, args.empty_ids.cast_unsigned() as usize, 0),
                    );
                    ui.property(quantity, Property::Hidden(false));
                    ui.property(quantity, Property::Other(0xc, selected_flag, 0));
                } else if !self.dealer_mode && (self.mode == 0 || self.mode == 2) {
                    ui.property(quantity, Property::Hidden(true));
                }
            }
            if let Some(price_text) = r.price {
                if args.price > 0 && !args.mission {
                    let text = format_grouped_number(ui, args.price, -1);
                    ui.property(price_text, Property::SetText(Some(&text)));
                    ui.property(price_text, Property::Other(0xc, selected_flag, 0));
                    if transfer {
                        prop(ui, self.transfer.price, Property::SetText(Some(&text)));
                        flags_or(ui, self.transfer.good_deal, ACTIVE | VISIBLE);
                        let show = if self.dealer_mode {
                            self.trade_mode == 1
                        } else {
                            self.dealer_trade_mode(ui) == Some(1)
                        };
                        if show {
                            flags_or(ui, self.transfer.good_deal, ACTIVE | VISIBLE);
                        } else {
                            flags_and(ui, self.transfer.good_deal, 0xfc);
                        }
                    }
                    prop(ui, r.good_deal, Property::Inactive(false));
                } else {
                    ui.property(price_text, Property::SetText(Some(&[])));
                    prop(ui, r.good_deal, Property::Inactive(true));
                    if transfer {
                        prop(ui, self.transfer.price, Property::SetText(Some(&[])));
                        prop(ui, self.transfer.good_deal, Property::Inactive(true));
                    }
                }
            }
            if args.mission {
                prop(ui, r.mission_text, Property::Other(0x1e, 0x576, 0));
            } else {
                prop(ui, r.mission_text, Property::SetText(Some(&[])));
            }
            if let Some(damage) = r.damage {
                let health = args.health.cast_unsigned() as usize;
                let colour = if args.health >= 70 {
                    0xff30_c24b
                } else if args.health >= 30 {
                    0xff26_eaf5
                } else {
                    0xff26_26ff
                };
                ui.property(damage, Property::Other(0x40, 100, health));
                ui.property(damage, Property::Other(0x3f, colour, 0));
                if transfer {
                    prop(ui, self.transfer.damage, Property::Other(0x40, 100, health));
                    prop(ui, self.transfer.damage, Property::Other(0x3f, colour, 0));
                }
            }
            if let Some(toggle) = r.toggle {
                // Not the nanobots or the shield batteries; under the
                // weapons and equipment filters an unequipped good needs a
                // free hardpoint that takes it.
                let packed = arch_id == nanobot || arch_id == battery;
                let unmountable = !args.equipped
                    && (self.mode == 0 || self.mode == 2)
                    && (good.arch_good.is_none() || !self.view_has_hardpoint(ui, good, false));
                let show = args.show_toggle && !packed && !unmountable;
                ui.property(toggle, Property::Hidden(!show));
                if show {
                    ui.property(
                        toggle,
                        Property::Other(0x30, usize::from(!args.equipped), 0),
                    );
                }
            }
            if let (Some(deal), Some(arch_good)) = (r.good_deal, arch_good.as_ref()) {
                let (icon, ids) = match &self.input.market {
                    None => (0, 0),
                    Some(market) => {
                        if self.dealer.is_some() {
                            let p = f64::from(client_market::price(&market.market, arch_good.id));
                            if p >= f64::from(arch_good.good_sell_price) {
                                (0, 0x41a)
                            } else if p > f64::from(arch_good.bad_sell_price) {
                                (2, 0x41c)
                            } else {
                                (1, 0x41b)
                            }
                        } else {
                            let p = f64::from(client_market::price(&market.market, arch_good.id));
                            if p <= f64::from(arch_good.good_buy_price) {
                                (3, 0x417)
                            } else if p < f64::from(arch_good.bad_buy_price) {
                                (5, 0x419)
                            } else {
                                (4, 0x418)
                            }
                        }
                    }
                };
                ui.property(deal, Property::Mesh(GOOD_DEAL_ICONS[icon], b""));
                ui.property(deal, Property::ToolTip(ids));
                if transfer {
                    prop(ui, self.transfer.good_deal, Property::ToolTip(ids));
                    prop(
                        ui,
                        self.transfer.good_deal,
                        Property::Mesh(GOOD_DEAL_ICONS[icon], b""),
                    );
                }
            }
            prop(ui, r.view, Property::Other(0xc, selected_flag, 0));
            if let (Some(mesh), Some(button)) = (r.mesh, r.button) {
                let mut name_ids = 0;
                match arch_good.as_ref() {
                    Some(arch_good) => {
                        if let Some(icon) = &arch_good.item_icon {
                            ui.property(mesh, Property::Mesh(icon, b""));
                            if transfer {
                                prop(ui, self.transfer.mesh, Property::Mesh(icon, b""));
                            }
                        }
                        name_ids = arch_good.ids_name;
                    }
                    None => {
                        ui.property(mesh, Property::Other(0x17, usize::MAX, 0));
                    }
                }
                ui.property(mesh, Property::Other(0x19, 0x10000, 0x10000));
                prop(ui, self.info_card_view, Property::Other(0x19, 0, 0));
                ui.property(mesh, Property::Other(0xc, selected_flag, 0));
                ui.property(button, Property::Other(0xc, selected_flag, 0));
                ui.property(button, Property::ToolTip(name_ids));
            }
            if let (Some(button), Some(view), Some(name), Some(price_text), Some(quantity)) =
                (r.button, r.view, r.name, r.price, r.quantity)
            {
                let mut grey = !args.usable && !selected;
                let dark = [0x80, 0x80, 0x80, 0xff];
                let light = [0xc0, 0xc0, 0xc0, 0xff];
                ui.property(button, Property::Colour(dark, grey));
                ui.property(view, Property::Colour(dark, grey));
                ui.property(price_text, Property::Colour(light, grey));
                if arch_id == 0 {
                    grey = true;
                }
                ui.property(name, Property::Colour(light, grey));
                if args.empty_ids != 0 {
                    grey = true;
                }
                ui.property(quantity, Property::Colour(light, grey));
            }
        }
        *counter += 1;
        selected
    }

    // ---- the dealer's market list -------------------------------------------

    /// `FInventoryShipModel::GetCargoCapacityAndUsed`: the hold of the
    /// window's ship (the player's, or the ship dealer's package) and the
    /// cargo of its list.
    fn hold(&self, ui: &Ui) -> (f32, f32) {
        if self.ship_arch_id == 0 {
            return (0.0, 0.0);
        }
        let capacity = if self.ship_arch_id == self.input.ship_arch_id {
            self.input.hold_size
        } else {
            let dealers = self
                .dealer
                .and_then(|d| ui.widget::<NnInventory>(d))
                .and_then(|d| d.package.as_ref());
            self.package
                .as_ref()
                .or(dealers)
                .map_or(0.0, |p| p.hold_size)
        };
        (capacity, cargo_occupied(&self.ship_loadout))
    }

    /// `GetEquipment(arch)` and its good as a row of this window, of its
    /// partner or of the market shows it; `None` for one none has.
    fn view_of<'a>(&'a self, ui: &'a Ui, arch: u32) -> Option<&'a StockedGood> {
        let partner = |id: Option<NodeId>| id.and_then(|d| ui.widget::<NnInventory>(d));
        let windows = [Some(self), partner(self.dealer), partner(self.inventory)];
        let rows = windows
            .into_iter()
            .flatten()
            .flat_map(|w| w.ship_loadout.iter().map(|r| &r.view));
        let stocked = self.input.market.iter().flat_map(|m| m.stocked.iter());
        rows.chain(stocked).find(|v| v.arch_id == arch)
    }

    /// The volume of the equipment `arch` ([`Self::view_of`]).
    fn volume_of(&self, ui: &Ui, arch: u32) -> Option<f32> {
        self.view_of(ui, arch)?.equipment.as_ref().map(|e| e.volume)
    }

    /// `SetProperty(0x4f)`: a child under the mouse asks for its tool tip.
    /// The hold's full bar shows the free and the whole hold (ids 0x49b);
    /// the button of a row whose equip toggle is shown its text with
    /// "(Mounted)" or "(Cargo)" (0x52a, 0x52b); any other child shows its
    /// own.
    fn child_tool_tip(&self, ui: &mut Ui, from: NodeId) -> bool {
        if self.cargo_bars[1] == Some(from) {
            let (capacity, used) = self.hold(ui);
            let free = trunc_to_i32(f64::from(capacity) - f64::from(used));
            let total = trunc_to_i32(f64::from(capacity));
            let format = Self::catalog_text(ui, 0x49b, 0xff);
            let mut text = super::ship_trader::format_number(&format, free);
            text = super::ship_trader::format_number(&text, total);
            text.truncate(0xfe);
            let Some(control) = ui.win_control(from) else {
                return false;
            };
            let (o, half) = (control.offset, control.half_extents);
            let p = ui.node(from).map_or(Vector::ZERO, |n| n.position);
            ui.feed_tooltip_hover(&ToolTipHover {
                key: HoverKey::Ids(0x43b),
                ids_alt: 0x43b,
                caption: Some(text),
                world_pos: v(o.x + p.x, o.y + p.y, o.z + p.z),
                half_extents: half,
                live: true,
                ..ToolTipHover::default()
            });
            return true;
        }
        let Some(row) = self.rows.iter().find(|r| r.button == Some(from)) else {
            return false;
        };
        let shown = |t: &NodeId| ui.node(*t).is_some_and(|n| n.flags & VISIBLE != 0);
        let Some(toggle) = row.toggle.filter(shown) else {
            return false;
        };
        let (ids, half) = ui
            .win_control(from)
            .map_or((0, Vector::ZERO), |c| (c.tooltip_ids, c.half_extents));
        if ids == 0 {
            return false;
        }
        let mut state = 0;
        ui.property(toggle, Property::GetToggleState(&mut state));
        let mut text = Self::catalog_text(ui, ids.cast_unsigned(), SCRATCH_CHARS);
        let place = if state != 0 { 0x52a } else { 0x52b };
        text.extend(Self::catalog_text(ui, place, SCRATCH_CHARS));
        let world_pos = ui
            .widget::<WireWidget>(from)
            .map_or(Vector::ZERO, |w| w.wire.wire_center);
        ui.feed_tooltip_hover(&ToolTipHover {
            key: HoverKey::Object(from),
            caption: Some(text),
            world_pos,
            half_extents: half,
            live: true,
            ..ToolTipHover::default()
        });
        true
    }

    /// The hold's bar (`Draw`, `nn_inventory.cpp:2246`), with its three
    /// controls: the full bar's mesh is drawn with the children; a quad of
    /// black at alpha 0x0a, 0.001 in front of it, writes the depth over
    /// the used part, so that the empty bar's mesh, drawn after it with
    /// the depth function less-equal, covers the free part only. With an
    /// item under the mouse or a dealer's offer the selected bar's mesh
    /// goes over what lies past the first quad before that.
    fn draw_hold(&mut self, ui: &Ui, host: &mut dyn DrawHost) {
        let [Some(empty), Some(full), Some(selected)] = self.cargo_bars else {
            return;
        };
        let mut offer = 0;
        let dealer = self.dealer.and_then(|d| ui.widget::<NnInventory>(d));
        if self.field_910 == 0
            && let Some(dealer) = dealer
            && let Some(volume) = self.volume_of(ui, dealer.transfer_arch)
        {
            let take = trunc_to_i32(f64::from(dealer.field_988) * f64::from(volume));
            let mounts = matches!(self.mode, 0 | 2);
            if self.selected_index != -1 {
                let mounted = || {
                    self.dealer_mode || self.selected_loadout_item(ui).is_some_and(|i| i.equipped)
                };
                self.field_910 = if mounts && mounted() { 0 } else { take };
            } else if self.hint_hardpoint.is_none() && !mounts {
                offer = take;
            }
        }
        let Some(half) = ui.win_control(full).map(|c| c.half_extents) else {
            return;
        };
        let (capacity, used) = self.hold(ui);
        let bar = hold_bar(half.x, capacity, used, self.field_910, offer);
        let mut frame = full;
        if let Some(split) = bar.split {
            bar_mask(ui, host, full, split, half);
            if let Some(imm) = host.immediate() {
                imm.set_render_state(render_state::ZWRITEENABLE, 0);
            }
            submit_bar(ui, host, selected);
            frame = selected;
        }
        bar_mask(ui, host, frame, bar.used, half);
        submit_bar(ui, host, empty);
    }

    /// `CanBuyGood`: always outside the equipment dealer; the base's
    /// feeling and rank requirements, then a hardpoint for it in the
    /// partner's weapons and equipment filters (none without a ship) and a
    /// launcher in its ammo filter (none in an empty loadout).
    fn can_buy_good(&self, ui: &Ui, good_id: u32) -> bool {
        if self.trade_mode != 3 {
            return true;
        }
        let Some(market) = &self.input.market else {
            return false;
        };
        let rank_required = client_market::min_level(&market.market, good_id);
        let rank = self.input.rank_level;
        let feeling_required = client_market::min_rep(&market.market, good_id);
        if f64::from(feeling_required) > f64::from(self.base_feeling) {
            return false;
        }
        if (0..0x3e7).contains(&rank)
            && f64::from(rank) < f64::from(rank_required)
            && self.input.single_player
        {
            return false;
        }
        let partner_mode = self
            .inventory
            .and_then(|i| ui.widget::<NnInventory>(i))
            .map_or(0, |i| i.mode);
        // The weapons and equipment filters: a hardpoint of the partner's
        // ship view for the good (`FindHardpointForGood(good, 1)`).
        if (partner_mode == 0 || partner_mode == 2)
            && self.partner_find_hardpoint(ui, good_id, true).is_none()
        {
            return false;
        }
        // The ammunition filter: a launcher for it in the partner's list.
        if partner_mode == 1 {
            let arch = market
                .stocked
                .iter()
                .find(|g| g.good_id == good_id)
                .map_or(0, |g| g.arch_id);
            return has_launcher_for(&self.partner_ship(ui).0, arch);
        }
        true
    }

    /// `SortMarketGoodsByName`: the goods this player can buy first, each
    /// group by the equipment's name (`_wcsicmp`), in bubble passes.
    fn sort_by_name(&self, ui: &Ui, goods: &mut Vec<StockedGood>) {
        let mut records: Vec<(StockedGood, bool, Vec<u16>)> = goods
            .drain(..)
            .map(|g| {
                let can_buy = self.can_buy_good(ui, g.good_id);
                let name = g.equipment.as_ref().map_or_else(Vec::new, |e| {
                    Self::catalog_text(ui, e.ids_name.cast_unsigned(), 0x40)
                });
                (g, can_buy, name)
            })
            .collect();
        let mut sorted = false;
        while !sorted {
            sorted = true;
            for pair in 0..records.len().saturating_sub(1) {
                let (a, b) = (&records[pair], &records[pair + 1]);
                let swap = (!a.1 && b.1)
                    || (a.1 == b.1 && wcsicmp(&a.2, &b.2) == std::cmp::Ordering::Greater);
                if swap {
                    records.swap(pair, pair + 1);
                    sorted = false;
                }
            }
        }
        goods.extend(records.into_iter().map(|r| r.0));
    }

    /// `SortEquipmentMarketGoods`: buyable first, then the class, the
    /// special flag and the package price.
    fn sort_equipment(&self, ui: &Ui, goods: &mut Vec<StockedGood>) {
        let mut records: Vec<(StockedGood, bool, u32, bool, f32)> = goods
            .drain(..)
            .map(|g| {
                let price = self.market_package_price(ui, g.good_id).cast_unsigned() as f32;
                let can_buy = self.can_buy_good(ui, g.good_id);
                let (class, special) = g
                    .equipment
                    .as_ref()
                    .map_or((0, false), |e| (e.class_type, e.special));
                (g, can_buy, class, special, price)
            })
            .collect();
        let mut sorted = false;
        while !sorted {
            sorted = true;
            for pair in 0..records.len().saturating_sub(1) {
                let (a, b) = (&records[pair], &records[pair + 1]);
                let swap = if !a.1 && b.1 {
                    true
                } else if a.1 == b.1 {
                    if a.2.cast_signed() > b.2.cast_signed() {
                        true
                    } else if a.2 == b.2 {
                        u8::from(a.3) > u8::from(b.3)
                            || (a.3 == b.3 && f64::from(a.4) > f64::from(b.4))
                    } else {
                        false
                    }
                } else {
                    false
                };
                if swap {
                    records.swap(pair, pair + 1);
                    sorted = false;
                }
            }
        }
        goods.extend(records.into_iter().map(|r| r.0));
    }

    /// The can-buy flags the sorts leave in the market entries, by good.
    fn can_buy_flags(&self, ui: &Ui, goods: &[StockedGood]) -> Vec<bool> {
        goods
            .iter()
            .map(|g| self.can_buy_good(ui, g.good_id))
            .collect()
    }

    /// `GetMarketPackagePrice`: the good's market price, plus its free ammo
    /// that the market stocks, the hold takes and the ammo cap allows (the
    /// partner's ship: no hold without one).
    fn market_package_price(&self, ui: &Ui, good_id: u32) -> i32 {
        let Some(market) = &self.input.market else {
            return 0;
        };
        let mut price = trunc_to_i32(f64::from(client_market::price(&market.market, good_id)));
        let Some(good) = market.stocked.iter().find(|g| g.good_id == good_id) else {
            return price;
        };
        let Some(ammo) = &good.free_ammo else {
            return price;
        };
        let mut count = ammo.count;
        if ammo.stock <= 0 {
            count = 0;
        } else if ammo.stock < count {
            count = ammo.stock;
        }
        let gun_volume = good.equipment.as_ref().map_or(0.0, |e| e.volume);
        // The ship whose hold and list count: the partner's on a dealer,
        // else this window's.
        let (owner_list, owner_ship) = if self.dealer_mode {
            self.partner_ship(ui)
        } else {
            (self.ship_loadout.clone(), self.ship_arch_id)
        };
        if f64::from(gun_volume) > 0.0 && f64::from(ammo.volume) > 0.0 {
            // `GetCargoCapacityAndUsed`: the ship's hold (the player's ship,
            // the only one a window shows yet) and its list's cargo; 0
            // without a ship.
            let (capacity, used) = if owner_ship == 0 {
                (0.0_f32, 0.0_f32)
            } else {
                (self.input.hold_size, cargo_occupied(&owner_list))
            };
            let mut fit = trunc_to_i32(
                (f64::from(capacity) - f64::from(used) - f64::from(gun_volume))
                    / f64::from(ammo.volume),
            );
            if fit < 0 {
                fit = 0;
            }
            if count > fit {
                count = fit;
            }
        }
        // `MAX_PLAYER_AMMO` less the ammunition the owner carries.
        let room = self.input.max_player_ammo - carried_count(&owner_list, ammo.arch_id);
        if count > room {
            count = room;
        }
        price = price.wrapping_add(count.wrapping_mul(ammo.price));
        price
    }

    /// `RefreshMarketList`: the commodity (1) or equipment (3) dealer's rows
    /// from the base's market, the row count's bookkeeping.
    fn refresh_market_list(&mut self, ui: &mut Ui) {
        let Some(market) = self.input.market.clone() else {
            return;
        };
        let mut category = 0;
        if self.trade_mode == 1 {
            self.mode = 4;
        } else if self.trade_mode == 3 {
            category = 1;
        }
        let mut goods: Vec<StockedGood> = market.collect_category(category).cloned().collect();
        if self.trade_mode == 3 {
            self.sort_equipment(ui, &mut goods);
        } else {
            self.sort_by_name(ui, &mut goods);
        }
        let can_buy = self.can_buy_flags(ui, &goods);
        let mut counter = 0;
        let mut selected_arch = None;
        for (good, can) in goods.iter().zip(can_buy) {
            let stock = market.market.get(&good.good_id).map_or(0, |e| e.stock);
            if stock <= 0 {
                continue;
            }
            let filter = if self.trade_mode == 3 {
                good.filter_mode
            } else if good.arch_price_zero {
                5
            } else {
                4
            };
            let price = self.market_package_price(ui, good.good_id);
            if self.fill_market_row(ui, &mut counter, good, filter, stock, price, can)
                && selected_arch.is_none()
            {
                selected_arch = Some(good.arch_id);
            }
        }
        // The first entry reported selected shows its archetype's card.
        if let Some(arch) = selected_arch {
            self.show_item_card(ui, arch);
        }
        self.field_4e2 = false;
        self.update_row_visibility(ui, counter);
        if counter != self.row_count {
            prop(
                ui,
                self.inventory_scroll,
                Property::ScrollRange(0, counter - 1),
            );
            if self.first_row != 0 && (self.first_row + 5).cast_unsigned() > counter.cast_unsigned()
            {
                self.first_row = if counter.cast_unsigned() > 5 {
                    counter - 5
                } else {
                    0
                };
                prop(
                    ui,
                    self.inventory_scroll,
                    Property::ScrollValue(self.first_row),
                );
            }
            self.row_count = counter;
            self.refresh_market_list(ui);
        }
        if counter == 0 || self.selected_index.cast_unsigned() >= counter.cast_unsigned() {
            self.selected_index = -1;
        }
        // The equipment dealer points the partner's ship view at the good:
        // the hardpoints it can go on light up.
        if self.trade_mode == 3 {
            let good = self.selected_market_good(ui);
            let mount = market
                .stocked
                .iter()
                .find(|g| good != 0 && g.good_id == good)
                .map(|g| g.mount.clone());
            if let Some(mount) = mount
                && let Some(view) = self
                    .inventory
                    .and_then(|i| ui.widget::<NnInventory>(i))
                    .and_then(|p| p.ship_view)
                && let Some(view) = ui.widget_mut::<ShipViewControl>(view)
            {
                view.select_mount(mount, true);
            }
        }
    }

    // ---- Update ---------------------------------------------------------------

    /// `NN_Inventory::Update`: the children, a pending bind, the list, the
    /// scroll bar without a ship, the jettison's pause.
    fn inventory_update(&mut self, ui: &mut Ui, id: NodeId) {
        self.own_id = Some(id);
        ui.base_update(id);
        if self.need_bind {
            self.bind_controls(ui, id);
            // `G_NnMainButton->FreeScaledBackground()`.
            crate::neuronet::main_button::free_scaled_background(ui);
        }
        self.refresh_item_list(ui);
        if self.input.ship_arch_id == 0 {
            prop(ui, self.inventory_scroll, Property::ScrollRange(0, 0));
        }
        if self.field_914 > 0.0 {
            // `GetClientFrameTimeCapped`: the interface's frame time.
            let remaining = f64::from(self.field_914) - ui.frame_time;
            self.field_914 = remaining as f32;
            if remaining < 0.0 {
                self.field_914 = 0.0;
            }
        }
    }

    /// `NN_Dealer::Update`: the partner's visibility and panes, the
    /// children, then while active the list and the welcome, buy, sell,
    /// transfer and quantity controls from the two windows' selections.
    fn dealer_update(&mut self, ui: &mut Ui, id: NodeId) {
        self.own_id = Some(id);
        if let Some(inv) = self.inventory {
            let visible = ui.node(inv).map_or(0, |n| n.flags & VISIBLE);
            if let Some(n) = ui.node_mut(id) {
                n.flags = (n.flags & !VISIBLE) | visible;
            }
            let (facts, stats, values) = (
                self.info_card_facts,
                self.info_card_stats,
                self.info_card_values,
            );
            if let Some(i) = ui.widget_mut::<NnInventory>(inv)
                && i.info_card_facts.is_none()
            {
                i.info_card_facts = facts;
                i.info_card_stats = stats;
                i.info_card_values = values;
            }
        }
        ui.base_update(id);
        if ui.node(id).is_none_or(|n| n.flags & ACTIVE == 0) {
            return;
        }
        if self.trade_mode == 1 || self.trade_mode == 3 {
            self.refresh_market_list(ui);
        } else if self.trade_mode == 2 {
            // The package's loadout (`RefreshItemList(&Ship.Loadout, 0,
            // 0)`) and the selected item's card.
            self.refresh_item_list(ui);
            if let Some(item) = self.selected_loadout_item(ui) {
                self.show_item_card(ui, item.view.arch_id);
            }
            self.field_4e2 = false;
        }
        let c = self.dealer_controls;
        hide(ui, c.error_help, true);
        self.field_4e2 = false;
        let own = self.selected_index != -1;
        // The partner's selected item (`GetSelectedItem`).
        let partner_item = self
            .inventory
            .and_then(|i| ui.widget::<NnInventory>(i))
            .and_then(|i| i.selected_loadout_item(ui));
        let mut partner = partner_item.is_some();
        let mut any = own || partner;
        if self.field_98c {
            any = false;
            partner = false;
        }
        let t = self.transfer;
        hide(ui, c.welcome_text, any);
        hide(ui, c.welcome_line, any);
        hide(ui, c.welcome_help, any);
        hide(ui, c.buy_text, !own);
        hide(ui, c.buy_arrow, !own);
        hide(ui, c.sell_text, !partner);
        hide(ui, c.sell_arrow, !partner);
        hide(ui, c.buy_sell_trade_button, !any);
        hide(ui, t.button, !any);
        hide(ui, t.view, !any);
        hide(ui, t.mesh, !any);
        hide(ui, t.name, !any);
        hide(ui, c.transfer_quantity, !any);
        hide(ui, t.damage, !partner);
        hide(ui, t.price, !any);
        if self.trade_mode != 1 {
            flags_and(ui, t.good_deal, 0xfc);
        } else {
            hide(ui, t.good_deal, !any);
            if let Some(w) = c
                .buy_sell_trade_button
                .and_then(|b| ui.widget_mut::<WireWidget>(b))
            {
                w.wire.sound_slot = if own { 0x25 } else { 0 };
            }
        }
        for control in [
            c.quantity_prompt,
            c.quantity_slider,
            c.quantity_text,
            c.quantity_price,
            c.quantity_total,
            c.transfer_price_text,
            c.quantity_total_text,
            c.quantity_edit,
            c.plus_minus,
        ] {
            hide(ui, control, !any);
        }
        let caption = if self.trade_mode == 2 {
            0x32d
        } else if own {
            0x32e
        } else {
            0x32f
        };
        prop(ui, c.buy_sell_trade_button, Property::ToolTip(caption));
        prop(
            ui,
            c.plus_minus,
            Property::Other(0x1e, if own { 0x482 } else { 0x481 }, 0),
        );
        let hide_transfer = !any;
        if self.field_9f4 != hide_transfer {
            self.field_9f4 = hide_transfer;
            // The partner's selected stack whole, 1 without one.
            self.field_988 = partner_item.as_ref().map_or(1, |item| item.count);
            prop(ui, c.quantity_slider, Property::ScrollValue(self.field_988));
            let digits: Vec<u16> = self.field_988.to_string().encode_utf16().collect();
            prop(ui, c.quantity_edit, Property::SetText(Some(&digits)));
        }
        // With a selection: the unit price, the quantity and its limits,
        // the reasons nothing can be bought and the total.
        let mut max_count = 0;
        if any {
            let price = super::repair::format_grouped_number(ui, self.transfer_price, -1);
            prop(ui, c.transfer_price_text, Property::SetText(Some(&price)));
            if self.field_988 == 0 {
                self.field_988 = 1;
                prop(
                    ui,
                    c.quantity_edit,
                    Property::SetText(Some(&[u16::from(b'1')])),
                );
            }
            if own {
                let mut why;
                let mut rank_required = 0.0f32;
                if self.trade_mode != 2 {
                    let good = self.selected_market_good(ui);
                    let limits = self.buy_limit_input(ui, good);
                    self.refresh_partner_hint(ui, &limits);
                    let limits = self.buy_limit_input(ui, good);
                    (max_count, why) = super::dealer_limits::max_buy_count(&limits);
                    if (why == 0 || why == 2)
                        && let Some(market) = self.input.market.clone()
                    {
                        rank_required = client_market::min_level(&market.market, good);
                        let rank = self.input.rank_level;
                        let feeling_required = client_market::min_rep(&market.market, good);
                        if self.input.single_player
                            && (0..0x3e7).contains(&rank)
                            && f64::from(rank) < f64::from(rank_required)
                        {
                            why = 5;
                            max_count = 0;
                        } else if f64::from(self.base_feeling) < f64::from(feeling_required) {
                            why = 6;
                            max_count = 0;
                        }
                        // The partner's weapons and equipment filters: no
                        // hardpoint for the good at all (reason 7); with
                        // something to buy, no free one (reason 8).
                        let partner_mode = self
                            .inventory
                            .and_then(|i| ui.widget::<NnInventory>(i))
                            .map(|p| p.mode);
                        if matches!(partner_mode, Some(0 | 2)) {
                            if self.partner_find_hardpoint(ui, good, true).is_none() {
                                max_count = 0;
                                why = 7;
                            } else if max_count > 0
                                && self.partner_find_hardpoint(ui, good, false).is_none()
                            {
                                max_count = 0;
                                why = 8;
                            }
                        }
                    }
                } else {
                    (max_count, why) = self.transfer_limit(ui, self.transfer_count);
                }
                if max_count != 0 {
                    prop(ui, c.quantity_slider, Property::ScrollRange(1, max_count));
                    if self.field_988 > max_count {
                        self.field_988 = max_count;
                        prop(ui, c.quantity_slider, Property::ScrollValue(max_count));
                        let digits: Vec<u16> = max_count.to_string().encode_utf16().collect();
                        prop(ui, c.quantity_edit, Property::SetText(Some(&digits)));
                    }
                } else {
                    let error = match why {
                        1 => Some((0x47e, 0)),
                        2 => Some((0x47f, 0)),
                        3 => Some((0x480, 0)),
                        4 => Some((0x490, 0)),
                        5 => Some((0x61b, trunc_to_i32(f64::from(rank_required)))),
                        6 => Some((0x61c, 0)),
                        7 => Some((0x637, 0)),
                        8 => Some((0x63f, 0)),
                        9 => Some((0x3a4, 0)),
                        10 => Some((0x3a5, 0)),
                        11 => Some((0x3cf, 0)),
                        _ => None,
                    };
                    if let Some((ids, arg)) = error {
                        self.show_error_text(ui, ids, arg);
                    }
                }
                // The maximum, the edit box's limit and the prompt.
                let digits: Vec<u16> = max_count.to_string().encode_utf16().collect();
                prop(ui, c.transfer_quantity, Property::SetText(Some(&digits)));
                if max_count > 1 {
                    prop(ui, c.quantity_edit, Property::Other(0x43, 1, 8));
                    hide(ui, c.quantity_prompt, false);
                } else {
                    prop(ui, c.quantity_edit, Property::Other(0x43, 0, 0));
                    hide(ui, c.quantity_prompt, true);
                }
                // A ship keeps its engine.
                if self.trade_mode == 2 && self.shows_engine(ui) {
                    self.show_error_text(ui, 0x52d, 0);
                }
            } else {
                // The partner's item sold, up to its stack; not a mission's,
                // nor an engine.
                prop(
                    ui,
                    c.quantity_slider,
                    Property::ScrollRange(1, self.transfer_count),
                );
                if matches!(self.trade_mode, 1 | 3)
                    && partner_item.as_ref().is_some_and(|item| item.mission)
                {
                    self.show_error_text(ui, 0x575, 0);
                }
                if self.shows_engine(ui) {
                    let ids = if self.trade_mode == 2 { 0x52d } else { 0x52c };
                    self.show_error_text(ui, ids, 0);
                }
                let digits: Vec<u16> = self.transfer_count.to_string().encode_utf16().collect();
                prop(ui, c.transfer_quantity, Property::SetText(Some(&digits)));
                let edit = if self.transfer_count > 1 {
                    Property::Other(0x43, 1, 8)
                } else {
                    Property::Other(0x43, 0, 0)
                };
                prop(ui, c.quantity_edit, edit);
            }
            let total = super::repair::format_grouped_number(
                ui,
                self.field_988.wrapping_mul(self.transfer_price),
                -1,
            );
            prop(ui, c.quantity_total_text, Property::SetText(Some(&total)));
        }
        if self.trade_mode == 2 {
            self.ship_dealer_lines(ui);
        }
        let (traded, pending, refit, pending_good) = self
            .inventory
            .and_then(|i| ui.widget::<NnInventory>(i))
            .map_or((false, false, false, 0), |i| {
                (
                    i.field_3b8,
                    i.field_3c0 || i.field_3b9,
                    i.field_3c1,
                    i.field_3bc,
                )
            });
        if traded {
            for control in [
                c.buy_sell_trade_button,
                c.buy_text,
                c.buy_arrow,
                c.sell_text,
                c.sell_arrow,
            ] {
                hide(ui, control, true);
            }
        }
        if pending {
            prop(ui, c.error_help, Property::Other(0x1e, 0, 0));
        }
        // The partner's pending good no longer fits: the selection drops
        // when it is the good selected here and none can be bought.
        if refit {
            if let Some(partner) = self.inventory.and_then(|i| ui.widget_mut::<NnInventory>(i)) {
                partner.field_3c1 = false;
            }
            if self.selected_index != -1
                && self.trade_mode != 2
                && max_count == 0
                && self.selected_market_good(ui) == pending_good
            {
                self.clear_selection(ui, id);
                prop(ui, c.error_help, Property::Other(0x1e, 0, 0));
            }
        }
    }

    /// `NnDealer::Update`'s limit on what the ship dealer hands over
    /// (`nn_dealer.cpp:800`), from the item's `count`: what fits the
    /// partner's hold (reason 4 for none), and of the nanobots and shield
    /// batteries what the new ship still takes (reasons 9 and 10).
    fn transfer_limit(&self, ui: &Ui, count: i32) -> (i32, i32) {
        let (mut count, mut why) = (count, 0);
        let partner = self.inventory.and_then(|i| ui.widget::<NnInventory>(i));
        let (Some(item), Some(partner)) = (self.selected_loadout_item(ui), partner) else {
            return (count, why);
        };
        let volume = item.view.equipment.as_ref().map_or(0.0, |e| e.volume);
        if volume > 0.0 {
            // `GetCargoCapacityAndUsed` of the partner, whose dealer this
            // window is.
            let capacity = if partner.ship_arch_id == partner.input.ship_arch_id {
                partner.input.hold_size
            } else {
                self.package.as_ref().map_or(0.0, |p| p.hold_size)
            };
            let free = f64::from(capacity) - f64::from(cargo_occupied(&partner.ship_loadout));
            count = count.min(trunc_to_i32(free / f64::from(volume)));
            if count == 0 {
                why = 4;
            }
        }
        let arch = item.view.arch_id;
        let nanobots = arch == neuron_core::id::create_id(b"ge_s_repair_01");
        if nanobots || arch == neuron_core::id::create_id(b"ge_s_battery_01") {
            // The limits of the ship the partner shows.
            let limits = if partner.ship_arch_id == partner.input.ship_arch_id {
                partner.input.packed_limits
            } else {
                self.package
                    .as_ref()
                    .map(|p| (p.nanobot_limit, p.battery_limit))
            };
            if let Some((nanobot_limit, battery_limit)) = limits {
                let limit = if nanobots {
                    nanobot_limit
                } else {
                    battery_limit
                };
                let room = limit.wrapping_sub(carried_count(&partner.ship_loadout, arch));
                if count > room && limit >= 0 {
                    count = room;
                }
                if count <= 0 {
                    count = 0;
                    why = if nanobots { 9 } else { 10 };
                }
            }
        }
        (count, why)
    }

    /// The transfer panel shows an engine (`GetEquipment(+0x390)`).
    fn shows_engine(&self, ui: &Ui) -> bool {
        self.view_of(ui, self.transfer_arch)
            .and_then(|v| v.equipment.as_ref())
            .is_some_and(|e| e.class_type == ENGINE_CLASS)
    }

    /// `NnDealer::BuyShip`: the cost (the package's price less the
    /// trade-in, less what the market pays for this window's loadout, plus
    /// what it pays for the partner's, both against the partner's saved
    /// list); above the credits (signed) the "not_enough_money" voice and
    /// nothing more. Else the purchase for the client to send (the
    /// partner's list on this window's hull, [`ship_purchase_messages`]),
    /// both windows' lists emptied (`Ship.Clear()`), the repair tab
    /// refreshed with `force` (disabled), the weapon groups cleared and
    /// `HudPostCommand(0x6b, 0)`, then the "ship_purchase_complete" voice
    /// (the client's, after its sends).
    fn buy_ship(&mut self, ui: &mut Ui) {
        let Some(partner) = self.inventory.and_then(|i| ui.widget::<NnInventory>(i)) else {
            return;
        };
        let partner_rows = partner.ship_loadout.clone();
        let saved = partner.saved_ids.clone();
        let market = self.input.market.clone();
        // Each window's own items alone: what went over to the other one
        // is neither sold nor bought.
        let resale = |rows: &[LoadoutRow], owner: RowOwner| {
            market.as_deref().map_or(0, |m| {
                loadout_resale_value(rows, Some(owner), Some(&saved), m)
            })
        };
        let own = resale(&self.ship_loadout, RowOwner::Dealer);
        let player = resale(&partner_rows, RowOwner::Inventory);
        let cost = self
            .field_9f8
            .wrapping_sub(self.field_9fc)
            .wrapping_sub(own)
            .wrapping_add(player);
        if self.input.credits < cost {
            ui.request(crate::client::ClientRequest::NnVoice(
                neuron_core::id::create_id(b"not_enough_money"),
            ));
            return;
        }
        ui.request(crate::client::ClientRequest::BuyShip(ShipPurchase {
            good_id: self.field_97c,
            loadout: partner_rows.iter().map(loadout_record).collect(),
            ship_arch_id: self.ship_arch_id,
            cost,
        }));
        self.ship_loadout.clear();
        if let Some(p) = self.inventory.and_then(|i| ui.widget_mut::<NnInventory>(i)) {
            p.ship_loadout.clear();
        }
        crate::base::nav_services::refresh_bar_repair_tab(ui, true);
        ui.post_command(0x6b);
    }

    /// `NnDealer::Update`'s ship dealer lines: the help shown with nothing
    /// chosen on either window; the ship's price (the hull's, less what the
    /// market pays for the package's loadout, plus what it pays for the
    /// player's, not below 0, ids 0x3c9); and with the problem line, a cost
    /// (that less the player's ship's trade-in) above the player's credits
    /// hides the continue button and names the shortfall (ids 0x630), else
    /// the button shows and the line empties.
    fn ship_dealer_lines(&mut self, ui: &mut Ui) {
        let c = self.dealer_controls;
        let partner = self.inventory.and_then(|i| ui.widget::<NnInventory>(i));
        let partner_selected = partner.map_or(-1, |p| p.selected_index);
        let (partner_rows, saved) = partner.map_or((Vec::new(), Vec::new()), |p| {
            (p.ship_loadout.clone(), p.saved_ids.clone())
        });
        if let Some(n) = c.welcome_help.and_then(|h| ui.node_mut(h)) {
            if self.selected_index == -1 && partner_selected == -1 {
                n.flags |= 3;
            } else {
                n.flags &= 0xfc;
            }
        }
        let market = self.input.market.clone();
        // Each window's own items alone: what went over to the other one
        // is neither sold nor bought.
        let resale = |rows: &[LoadoutRow], owner: RowOwner| {
            market.as_deref().map_or(0, |m| {
                loadout_resale_value(rows, Some(owner), Some(&saved), m)
            })
        };
        let own = resale(&self.ship_loadout, RowOwner::Dealer);
        let player = resale(&partner_rows, RowOwner::Inventory);
        let ship_price = self.field_9f8.wrapping_sub(own).wrapping_add(player).max(0);
        let text = format_grouped_number(ui, ship_price, 0x3c9);
        prop(ui, c.ship_price, Property::SetText(Some(&text)));
        let cost = self
            .field_9f8
            .wrapping_sub(self.field_9fc)
            .wrapping_sub(own)
            .wrapping_add(player);
        let credits = self.input.credits;
        if c.ship_buy_problem.is_some() && cost > credits {
            hide(ui, c.continue_button, true);
            hide(ui, c.continue_text, true);
            let shortfall = format_grouped_number(ui, cost.wrapping_sub(credits), -1);
            let format = Self::catalog_text(ui, 0x630, SCRATCH_CHARS);
            let line = super::arrival_text::format_strings(&format, &[&shortfall]);
            prop(ui, c.ship_buy_problem, Property::SetText(Some(&line)));
        } else {
            hide(ui, c.continue_button, false);
            hide(ui, c.continue_text, false);
            prop(ui, c.ship_buy_problem, Property::Other(0x1e, 0, 0));
        }
    }

    // ---- the open -------------------------------------------------------------

    /// Slot 23's 0xEF01 (`NN_Inventory::Slot23`): `WinControl`'s (placed at
    /// the parent, shown), the dealer shown, both updated.
    fn open_window(&mut self, ui: &mut Ui, id: NodeId) {
        if let Some(parent) = ui.node(id).and_then(|n| n.parent()) {
            let position = ui.node(parent).map_or(Vector::ZERO, |n| n.position);
            self.set_position(ui, id, position);
        }
        flags_or(ui, Some(id), ACTIVE | VISIBLE);
        flags_or(ui, self.dealer, ACTIVE | VISIBLE);
        self.update(ui, id);
        if let Some(dealer) = self.dealer {
            ui.lend(id, self, |ui| {
                let _ = with_window(ui, Some(dealer), |d, ui, did| d.update(ui, did));
            });
            // The ship dealer restores the player's ship view, once its
            // package has arrived (`set_ship_package` does it otherwise).
            let ready = ui
                .widget::<NnInventory>(dealer)
                .is_some_and(|d| d.trade_mode == 2 && d.package.is_some() && d.field_98c);
            if ready {
                ui.lend(id, self, |ui| restore_player_ship_view(ui, dealer));
            }
        }
    }

    /// Property 0x48: the window opens (the result callback, which no
    /// caller gives, is not kept).
    fn open(&mut self, ui: &mut Ui, id: NodeId) {
        let trade = self.dealer_trade_mode(ui).unwrap_or(0);
        if let Some(dealer) = self.dealer {
            self.field_4e4 = true;
            ui.lend(id, self, |ui| {
                let _ = with_window(ui, Some(dealer), |d, ui, did| {
                    d.trade_mode = trade;
                    d.open_window(ui, did);
                });
            });
        }
        self.result_4e5 = true;
        // `+0x3a8`: the player's list saved.
        self.saved_ids = self.input.loadout.iter().map(|r| r.id).collect();
        if trade == 1 {
            self.set_mode(ui, id, 4, true);
        } else if trade == 2 || trade == 3 {
            self.set_mode(ui, id, 0, true);
        }
        self.ship_arch_id = self.input.ship_arch_id;
        self.load_ship(ui);
        if let Some(d) = self.dealer.and_then(|d| ui.widget::<NnInventory>(d)) {
            self.transfer = d.transfer;
        }
        self.refresh_item_list(ui);
        // `HudPostCommand(0x66, 0)` with a parent: the bar's `OnEvent`
        // opens the panel (`OpenPanel` with the info-card layout), served
        // as the call returns.
        if ui.parent(id).is_some() {
            ui.post_command(PANEL_ID.cast_unsigned());
        }
    }
}

impl Widget for NnInventory {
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
    /// `NN_Inventory::SetPosition`: `WinControl`'s, then the dealer's.
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
        if let Some(dealer) = self.dealer {
            ui.set_position(dealer, position);
        }
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `NN_Inventory::Create`: registered under the parent, hidden and
    /// inactive, the controls bound at the next look.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let _ = ui.base_create(id, parent);
        flags_and(ui, Some(id), 0xf8);
        self.need_bind = true;
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// `~NnInventory`: a dealer still attached is unlinked and deleted with
    /// its subtree, and the NavBar's dealer tab comes back
    /// (`NavBarShowDealerTab`); then the bar's panel 0x66 gets its origin
    /// back, `{0, 0x3d9ba5e3, 0xbfa4dd2f}`; then `WinControl`'s.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        if let Some(dealer) = self.dealer.take() {
            if ui.contains(dealer) {
                ui.reparent(dealer, None);
                ui.delete_tree(dealer);
            }
            crate::base::nav_services::show_dealer_tab(ui);
        }
        super::main_button::set_panel_origin(
            ui,
            PANEL_ID,
            Vector::new(
                0.0,
                f32::from_bits(0x3d9b_a5e3),
                f32::from_bits(0xbfa4_dd2f),
            ),
        );
        base::on_delete(ui, id, &mut self.control);
    }
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if self.dealer_mode {
            self.dealer_update(ui, id);
        } else {
            self.inventory_update(ui, id);
        }
    }
    /// `NN_Inventory::Draw` (`nn_inventory.cpp:2190`): nothing before the
    /// bind or without the HUD; the rows' draw layers, the two wire columns
    /// joined, `WinControl::Draw` (:2244): the frame mesh `Create` set
    /// (the own window's `CHAR_infowindow.cmp`, a dealer's
    /// `INV_biginforcard.cmp`, :1763-1784), then the children, then the
    /// hold's bar ([`NnInventory::draw_hold`]).
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if ui.services.game_option(GAME_OPT_HUD) == 0 || self.need_bind {
            return;
        }
        let page_row = |index: i32| {
            let row = index - self.first_row;
            (index >= 0 && (0..ROWS as i32).contains(&row)).then_some(row as usize)
        };
        let hover = page_row(self.hover_index);
        let selected = page_row(self.selected_index);
        let in_row = |row: &Row, c: NodeId| {
            [row.button, row.view, row.damage, row.toggle, row.mesh].contains(&Some(c))
        };
        for child in ui.children(id) {
            let mut layer = 0;
            if let Some(h) = hover
                && in_row(&self.rows[h], child)
            {
                layer = 1;
            }
            if let Some(s) = selected
                && in_row(&self.rows[s], child)
            {
                layer = 2;
            }
            if let Some(n) = ui.node_mut(child) {
                n.draw_layer = layer;
            }
        }
        let buttons: Vec<NodeId> = self.rows.iter().filter_map(|r| r.button).collect();
        let views: Vec<NodeId> = self.rows.iter().filter_map(|r| r.view).collect();
        if buttons.len() == ROWS {
            join_column(ui, &buttons);
        }
        if views.len() == ROWS {
            join_column(ui, &views);
        }
        base::draw(ui, id, &self.control, host);
        self.draw_hold(ui, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `NN_Inventory::Slot23`: 0xEF02 is `Close` (the attached dealer
    /// hidden with its trade mode reset, the window unlinked and deleted with
    /// its subtree; its ship view, loaded once more just before in the
    /// reference, goes with it); anything else is `WinControl`'s.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        if msg == 0xef02 {
            let dealer_shown = |d: &NodeId| ui.node(*d).is_some_and(|n| n.flags & VISIBLE != 0);
            if let Some(dealer) = self.dealer.filter(dealer_shown) {
                flags_and(ui, Some(dealer), 0xfc);
                if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
                    d.trade_mode = 0;
                }
            }
            // The window's own destructor runs: it is back in its node.
            ui.lend(id, self, |ui| {
                ui.reparent(id, None);
                ui.delete_tree(id);
            });
            return true;
        }
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_Inventory::SetProperty` / `NN_Dealer::SetProperty`: no message
    /// reaches `WinControl`'s. A row's hover (0x2c, 0x2d; the dealer's goes
    /// to the inventory's), the list's scroll (0x3e), the quantity edits
    /// and sliders (0x45, 0x3e) and the clicks (0x26, 0x1a).
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::ChildToolTip(from) => isize::from(self.child_tool_tip(ui, from)),
            Property::FromChild {
                msg: msg @ (0x2c | 0x2d),
                from,
                ..
            } => {
                self.row_hover(ui, msg, from);
                0
            }
            Property::ScrollChanged(from, value) if self.inventory_scroll == Some(from) => {
                self.first_row = value;
                0
            }
            // The dealer's quantity edit: no text puts the slider at 1;
            // otherwise its number (`swscanf("%d")`, 1 when there is none)
            // clamped to 1 and the transfer's count, written back when the
            // text differs, and the slider at it.
            Property::EditText { text, .. } if self.dealer_mode => {
                let c = self.dealer_controls;
                let Some(text) = text else {
                    prop(ui, c.quantity_slider, Property::ScrollValue(1));
                    return 0;
                };
                let value = scan_int(&text).unwrap_or(1);
                self.field_988 = if value < 1 {
                    1
                } else if value > self.transfer_count {
                    self.transfer_count
                } else {
                    value
                };
                let digits: Vec<u16> = self.field_988.to_string().encode_utf16().collect();
                if !wide_eq_ignore_ascii_case(&text, &digits) {
                    prop(ui, c.quantity_edit, Property::SetText(Some(&digits)));
                }
                prop(ui, c.quantity_slider, Property::ScrollValue(self.field_988));
                0
            }
            // The dealer's quantity slider: the quantity (not below 0) and
            // its edit box.
            Property::ScrollChanged(from, value)
                if self.dealer_mode && self.dealer_controls.quantity_slider == Some(from) =>
            {
                self.field_988 = value.max(0);
                let digits: Vec<u16> = self.field_988.to_string().encode_utf16().collect();
                prop(
                    ui,
                    self.dealer_controls.quantity_edit,
                    Property::SetText(Some(&digits)),
                );
                0
            }
            // The jettison quantity's edit (`QuantityControl[3]`): no text
            // puts the slider at 1; otherwise its number clamped to 1 and
            // the item's count, written back when the text differs, and the
            // slider at it.
            Property::EditText { from, text, .. }
                if !self.dealer_mode && self.quantity_controls[3] == Some(from) =>
            {
                let Some(text) = text else {
                    prop(ui, self.quantity_controls[1], Property::ScrollValue(1));
                    return 0;
                };
                let value = scan_int(&text).unwrap_or(0);
                self.field_93c = if value < 1 {
                    1
                } else if value > self.field_940 {
                    self.field_940
                } else {
                    value
                };
                let digits: Vec<u16> = self.field_93c.to_string().encode_utf16().collect();
                if !wide_eq_ignore_ascii_case(&text, &digits) {
                    prop(
                        ui,
                        self.quantity_controls[3],
                        Property::SetText(Some(&digits)),
                    );
                }
                prop(
                    ui,
                    self.quantity_controls[1],
                    Property::ScrollValue(self.field_93c),
                );
                0
            }
            // The jettison quantity's slider (`QuantityControl[1]`): the
            // quantity (not below 0) and its edit box.
            Property::ScrollChanged(from, value)
                if !self.dealer_mode && self.quantity_controls[1] == Some(from) =>
            {
                self.field_93c = value.max(0);
                let digits: Vec<u16> = self.field_93c.to_string().encode_utf16().collect();
                prop(
                    ui,
                    self.quantity_controls[3],
                    Property::SetText(Some(&digits)),
                );
                0
            }
            Property::FromChild {
                msg: 0x26 | 0x1a,
                from,
                ..
            } => self.click(ui, id, from),
            _ => 0,
        }
    }
}

/// `WINFACTORY<NN_Inventory>` and `WINFACTORY<NN_Dealer>`.
pub fn register(factory: &mut Factory) {
    factory.register(INVENTORY_CLASS, || Box::new(NnInventory::new_inventory()));
    factory.register(DEALER_CLASS, || Box::new(NnInventory::new_dealer()));
}

/// `swscanf(text, L"%d", &value)`: leading white space, an optional sign
/// and the digits after it; `None` when no digit follows. A value past the
/// `int` range saturates (the CRT's conversion is undefined there).
fn scan_int(text: &[u16]) -> Option<i32> {
    let mut chars = text
        .iter()
        .map(|&u| u32::from(u))
        .skip_while(|&u| matches!(u, 0x20 | 0x09..=0x0d))
        .peekable();
    let negative = match chars.peek() {
        Some(&0x2d) => {
            chars.next();
            true
        }
        Some(&0x2b) => {
            chars.next();
            false
        }
        _ => false,
    };
    let mut value: i64 = 0;
    let mut any = false;
    for u in chars {
        let Some(digit) = char::from_u32(u).and_then(|c| c.to_digit(10)) else {
            break;
        };
        any = true;
        value = (value * 10 + i64::from(digit)).min(i64::from(i32::MAX) + 1);
    }
    if !any {
        return None;
    }
    let value = if negative { -value } else { value };
    Some(i32::try_from(value).unwrap_or(if negative { i32::MIN } else { i32::MAX }))
}

/// `_wcsicmp(a, b) == 0` for the edit box's digits.
fn wide_eq_ignore_ascii_case(a: &[u16], b: &[u16]) -> bool {
    let lower = |u: u16| {
        if (0x41..=0x5a).contains(&u) {
            u + 0x20
        } else {
            u
        }
    };
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| lower(x) == lower(y))
}

/// The client's state for the open inventory and dealer windows, each
/// frame: their input, with the dealer's base feeling left as its
/// constructor read it.
pub fn refresh_input(ui: &mut Ui, input: &InventoryInput) {
    let mut loadout_changed = false;
    for name in [INVENTORY, DEALER] {
        if let Some(id) = ui.find_by_name(name)
            && let Some(w) = ui.widget_mut::<NnInventory>(id)
            && w.input != *input
        {
            let changed = w.input.loadout != input.loadout;
            w.input = input.clone();
            if changed {
                loadout_changed = true;
                // `RefreshItemList`'s resync: the view's items again and,
                // in the player's own list with a ship, the list sorted
                // from the player's (`SortFrom`).
                let _ = with_window(ui, Some(id), |w, ui, _| {
                    let reloaded = w.reload_damaged_hull(ui);
                    w.load_equipment(ui);
                    if !w.dealer_mode && w.ship_arch_id != 0 {
                        let source = w.input.loadout.clone();
                        w.sort_from(ui, &source);
                    }
                    // Next to an equipment dealer a reloaded hull is the Gf
                    // ship's too, with the window's list.
                    if reloaded && w.dealer_trade_mode(ui) == Some(3) {
                        let change = EquipChange {
                            gf_ship: w.ship_loadout.iter().map(|r| r.id).collect(),
                            ..EquipChange::default()
                        };
                        ui.request(crate::client::ClientRequest::EquipChange(change));
                    }
                });
            }
        }
    }
    // `RefreshItemList` after the list changed: next to an equipment
    // dealer, the partner's hint names the hardpoint the dealer's selected
    // good would go on again.
    if loadout_changed && let Some(dealer) = ui.find_by_name(DEALER) {
        let _ = with_window(ui, Some(dealer), |d, ui, _| {
            if d.trade_mode == 3 && d.inventory.is_some() {
                d.set_partner_hint(ui);
            }
        });
    }
    // Then the player's window's pending good (`+0x3bc`): one bought under
    // the weapons or equipment filter (`+0x3b9`) whose hardpoint the ship
    // view no longer finds drops the dealer's selection; any other
    // (`+0x3c0`) is handed to the dealer's update (`+0x3c1`). The trade
    // flag (`+0x3b8`) drops with the new list.
    if loadout_changed && let Some(id) = ui.find_by_name(INVENTORY) {
        let _ = with_window(ui, Some(id), |w, ui, _| {
            w.field_3b8 = false;
            if w.field_3b9 {
                w.field_3b9 = false;
                let fits = w
                    .ship_view
                    .and_then(|v| ui.widget::<ShipViewControl>(v))
                    .is_some_and(|view| {
                        let mount = w
                            .dealer
                            .and_then(|d| ui.widget::<NnInventory>(d))
                            .and_then(|d| d.input.market.as_deref())
                            .and_then(|m| m.stocked.iter().find(|g| g.good_id == w.field_3bc))
                            .map(|g| g.mount.clone())
                            .unwrap_or_default();
                        view.hardpoints.find_for_good(&mount, false).is_some()
                    });
                if !fits && let Some(dealer) = w.dealer {
                    let _ = with_window(ui, Some(dealer), |d, ui, did| d.clear_selection(ui, did));
                }
            }
            if w.field_3c0 {
                w.field_3c0 = false;
                w.field_3c1 = true;
            }
        });
    }
}

/// `NnDealer::ApplyPlayerStatsFeeling`: the open dealer takes the
/// statistics' feeling of its base's group (the first entry of it).
pub fn apply_player_stats_feeling(ui: &mut Ui, reputations: &[(u32, f32)]) {
    let dealer = ui.find_by_name(DEALER);
    if let Some(w) = dealer.and_then(|id| ui.widget_mut::<NnInventory>(id))
        && let Some(group) = w.input.base_group.filter(|&g| g != u32::MAX)
        && let Some(&(_, feeling)) = reputations.iter().find(|&&(g, _)| g == group)
    {
        w.base_feeling = feeling;
    }
}

fn set_input(ui: &mut Ui, id: NodeId, input: &InventoryInput) {
    if let Some(w) = ui.widget_mut::<NnInventory>(id) {
        w.input = input.clone();
        if w.dealer_mode {
            w.base_feeling = input.base_feeling;
        }
    }
}

/// `NnInventoryOpenDealer(trade_mode, ..., package)`: the inventory under
/// the bar's inventory button `panel_button` (made unless there is one),
/// the dealer next to it in `trade_mode` (1 commodities, 2 ships, 3
/// equipment), both bound and opened; then the dealer shows the ship
/// package `package` (property 0x13, the ship dealer's only). `None` when a dealer is up or a window cannot be made.
/// The bar takes the panel's origin ([`DEALER_PANEL_ORIGIN`]) and the
/// info-card layout, and the inventory's open posts 0x66, which the bar's
/// `OnEvent` answers with its animated open of the panel. Each window gets
/// `input` as the factory makes it.
pub fn open_dealer(
    ui: &mut Ui,
    panel_button: NodeId,
    trade_mode: i32,
    package: u32,
    input: &InventoryInput,
) -> Option<NodeId> {
    if ui.find_by_name(DEALER).is_some() {
        return None;
    }
    let mut created = false;
    let inventory = match ui.find_by_name(INVENTORY) {
        Some(i) if ui.node(i).is_some_and(|n| n.flags & 4 == 0) => i,
        _ => {
            let i = ui.create_by_class(
                Some(INVENTORY),
                INVENTORY,
                Some(panel_button),
                &mut Payload::None,
            )?;
            flags_and(ui, Some(i), 0xfc);
            created = true;
            i
        }
    };
    set_input(ui, inventory, input);
    // `NnMainButtonSetPanelOrigin(0x66, ...)`, `SetInfoCardLayout`: the bar's
    // open of the panel, which the window's open posts (0x66), takes them.
    super::main_button::set_dealer_layout(ui, PANEL_ID, DEALER_PANEL_ORIGIN);
    let parent = ui.node(inventory).and_then(|n| n.parent());
    if let Some(dealer) = ui.create_by_class(Some(DEALER), DEALER, parent, &mut Payload::None) {
        set_input(ui, dealer, input);
        // `NN_Dealer::NN_Dealer`'s tail: in single player the rank refresh
        // (`HudMessageQueueRequestRankRefresh`), else the player-stats
        // request (`IServer::RequestPlayerStats` with a zeroed block).
        ui.request(if input.single_player {
            crate::client::ClientRequest::RequestRankRefresh
        } else {
            crate::client::ClientRequest::RequestPlayerStats
        });
        flags_and(ui, Some(dealer), 0xfc);
        if let Some(i) = ui.widget_mut::<NnInventory>(inventory) {
            i.dealer = Some(dealer);
        }
        if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
            d.trade_mode = trade_mode;
            d.field_980 = 1;
        }
        let _ = with_window(ui, Some(dealer), |d, ui, id| d.bind_controls(ui, id));
        if created {
            let _ = with_window(ui, Some(inventory), |i, ui, id| i.bind_controls(ui, id));
        }
        if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
            d.inventory = Some(inventory);
        }
        flags_and(ui, Some(dealer), 0xfc);
    }
    let _ = with_window(ui, Some(inventory), |i, ui, id| i.open(ui, id));
    // Property 0x13: the dealer's `ShowShipPackage(package)` (the ship
    // dealer's only).
    if let Some(dealer) = ui.find_by_name(DEALER) {
        let _ = with_window(ui, Some(dealer), |d, ui, id| {
            d.show_ship_package(ui, id, package);
        });
    }
    Some(inventory)
}

/// The ship package the client resolved for the ship dealer `id`
/// (`ShowShipPackage`'s rest): the package kept, the hull's archetype, the
/// package's addons loaded on its model (`Ship.LoadShip(&Addons, 0)`) and
/// the hull's price.
/// An archetype's card texts as `ShowInfoCard` reads them: in ship mode the
/// ship's (`IdsName`, `IdsInfo1`, `IdsInfo`, the panes' `IdsInfo2` and
/// `IdsInfo3`); in item mode the good's (`IdsName`, `IdsInfo`), else the
/// equipment's, with its stat lines and, for a good whose hp class is 1
/// (`ShipViewEquipmentHpClass`: equipment without a hp type), the trade
/// report over the bases the player knows (`BuildCommodityByBaseRows`,
/// `SortCommodityByBaseRows(1)`).
#[must_use]
pub fn card_texts_of(
    data: &game_sim::data::config::GameData,
    catalogs: Option<&neuron_core::catalog::TextCatalogs>,
    visit_flags: &dyn Fn(u32) -> u8,
    arch: u32,
    ship: bool,
) -> InfoCardTexts {
    if ship {
        return data
            .archetypes
            .ships
            .get(&arch)
            .map(|s| InfoCardTexts {
                ids_name: s.eq_obj.root.ids_name,
                ids_first: s.ids_info1,
                ids_second: s.eq_obj.root.ids_info,
                ship_panes: [s.ids_info2, s.ids_info3],
                ship: true,
                ..InfoCardTexts::default()
            })
            .unwrap_or_default();
    }
    let all = &data.archetypes.equipment;
    let equipment = all.get(&arch);
    let mut texts = InfoCardTexts {
        stats: super::equip_stats::equip_stats(data, arch),
        ..InfoCardTexts::default()
    };
    if let Some(good) = data.goods.find_by_archetype(arch) {
        texts.ids_name = good.ids_name;
        texts.ids_first = good.ids_info;
        if super::ship_hardpoints::GoodMount::of(equipment, all).hp_class == 1 {
            let mut table = super::commodity_by_base::build_rows(data, catalogs, arch, visit_flags);
            super::commodity_by_base::sort_rows(&mut table, 1);
            texts.trade_report = Some(super::commodity_by_base::trade_report_lines(
                &table, catalogs,
            ));
        }
    } else if let Some(e) = equipment {
        texts.ids_name = e.root.ids_name;
        texts.ids_first = e.root.ids_info;
    }
    texts
}

/// The client's answer to [`crate::client::ClientRequest::InfoCardTexts`]:
/// the archetype's card texts in that mode kept by the window, which shows
/// them at its next update.
pub fn set_card_texts(ui: &mut Ui, id: NodeId, arch: u32, ship: bool, texts: InfoCardTexts) {
    let _ = with_window(ui, Some(id), |w, _, _| {
        w.card_texts.insert((arch, ship), texts);
    });
}

pub fn set_ship_package(ui: &mut Ui, id: NodeId, package: ShipPackage) {
    let _ = with_window(ui, Some(id), |d, ui, _| {
        if d.trade_mode != 2 {
            return;
        }
        d.field_97c = package.good_id;
        d.ship_arch_id = package.ship_arch_id;
        d.load_ship_from(ui, &package.addons, &package.model, false);
        d.field_9f8 = package.hull_price;
        d.package = Some(PackageHull {
            model: Rc::clone(&package.model),
            hold_size: package.hold_size,
            nanobot_limit: package.nanobot_limit,
            battery_limit: package.battery_limit,
        });
    });
    // The open (slot 23's 0xEF01) restores the player's ship view; a
    // package the client resolves after it does so on its arrival.
    let open = ui.node(id).is_some_and(|n| n.flags & ACTIVE != 0);
    let waiting = ui.widget::<NnInventory>(id).is_some_and(|d| d.field_98c);
    if open && waiting {
        restore_player_ship_view(ui, id);
    }
}

/// `NnDealer::RestorePlayerShipView` on the ship dealer `dealer`: the
/// purchase step's captions (continue 0x461 with tooltip 0x330, the buy
/// and sell texts 0x48a), the player's ship's trade-in value, then the
/// partner shows the package's hull with its loadout and takes the
/// player's equipment it can carry (`TransferEquipmentFromDealer`); both
/// windows updated after, as slot 23's 0xEF01 does.
pub fn restore_player_ship_view(ui: &mut Ui, dealer: NodeId) {
    let Some(Some((partner, arch, rows, package))) = with_window(ui, Some(dealer), |d, ui, _| {
        d.field_98c = false;
        let partner = d.inventory?;
        let c = d.dealer_controls;
        prop(ui, c.continue_text, Property::Other(0x1e, 0x461, 0));
        prop(ui, c.continue_button, Property::ToolTip(0x330));
        prop(ui, c.buy_text, Property::Other(0x1e, 0x48a, 0));
        prop(ui, c.sell_text, Property::Other(0x1e, 0x48a, 0));
        Some((
            partner,
            d.ship_arch_id,
            d.ship_loadout.clone(),
            d.package.clone(),
        ))
    }) else {
        return;
    };
    let trade_in = ui
        .widget::<NnInventory>(partner)
        .map_or(0, |p| p.input.ship_trade_in);
    if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
        d.field_9fc = trade_in;
    }
    let _ = with_window(ui, Some(partner), |p, ui, pid| {
        p.ship_arch_id = arch;
        if let Some(hull) = &package {
            p.load_ship_from(ui, &rows, &hull.model, true);
        }
        let _ = p.with_ship_view(ui, ShipHardpoints::build_list);
        p.transfer_equipment_from_dealer(ui, pid);
        p.update(ui, pid);
    });
    let _ = with_window(ui, Some(dealer), |d, ui, did| d.update(ui, did));
}

/// The bar's make of the player's own inventory (`NN_MainButton::OnScaleFinished`
/// for panel 0x66: `Win3DFindByName("NN_Inventory")`, else
/// `WinFactoryCreate("NN_Inventory", "NN_Inventory", button, 0)`) under
/// the bar's inventory button `panel_button`, with the input the window
/// reads; the bar's slot 23 0xEF01 ([`open_window`]) follows. `None` when the window
/// cannot be made.
pub fn open_own(ui: &mut Ui, panel_button: NodeId, input: &InventoryInput) -> Option<NodeId> {
    let window = match ui.find_by_name(INVENTORY) {
        Some(i) => {
            ui.reparent(i, Some(panel_button));
            i
        }
        None => ui.create_by_class(
            Some(INVENTORY),
            INVENTORY,
            Some(panel_button),
            &mut Payload::None,
        )?,
    };
    set_input(ui, window, input);
    Some(window)
}

/// `NnInventory::Slot23(0xEF01)` on the window `window`: the window and its
/// dealer shown and updated (the bar's `OnScaleFinished`).
pub fn open_window(ui: &mut Ui, window: NodeId) {
    let _ = with_window(ui, Some(window), |w, ui, id| w.open_window(ui, id));
}

/// The bar's open of the dealer's inventory panel (`NN_MainButton::
/// OpenPanel`, then `OnScaleFinished`), which the dealer's re-open through
/// the bar (D1135) leaves to its caller: the bar's state as its open leaves
/// it ([`super::main_button::panel_marked_open`], so its close reaches the
/// windows), the button shown, then placed at the panel's origin, the
/// window opened (slot 23's 0xEF01) and shown.
pub fn panel_opened(ui: &mut Ui, panel_button: NodeId, origin: Vector, window: NodeId) {
    super::main_button::panel_marked_open(ui, panel_button, PANEL_ID, origin);
    flags_or(ui, Some(panel_button), ACTIVE | VISIBLE);
    ui.set_position(panel_button, origin);
    let _ = with_window(ui, Some(window), |w, ui, id| w.open_window(ui, id));
    flags_or(ui, Some(window), ACTIVE | VISIBLE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_order_folds_ascii_case_only() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(wcsicmp(&w("boron"), &w("Boron")), std::cmp::Ordering::Equal);
        assert_eq!(
            wcsicmp(&w("Food Rations"), &w("H-Fuel")),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            wcsicmp(&w("Consumer Goods"), &w("Consumer")),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn a_dealer_starts_in_trade_mode_one_without_a_selection() {
        let d = NnInventory::new_dealer();
        assert!(d.dealer_mode);
        assert_eq!(d.trade_mode, 1);
        assert_eq!((d.selected_index, d.row_count, d.field_988), (-1, -1, 1));
        let i = NnInventory::new_inventory();
        assert!(!i.dealer_mode);
        assert_eq!(i.hover_index, -1);
    }

    fn click(ui: &mut Ui, window: NodeId, from: Option<NodeId>) -> isize {
        ui.property(
            window,
            Property::FromChild {
                msg: 0x26,
                from: from.expect("the control"),
                value: 0,
            },
        )
    }

    /// `NnInventoryOpenDealer` as r1's commodity trader opens it: the bar
    /// takes the panel's origin and the info-card layout, the inventory's
    /// open posts 0x66, and the bar's `OpenPanel` slides the inventory icon
    /// to the info card's target (C++ r1 `bd999998` for -0.075), then opens the
    /// windows; the cancel stack's 0x10 closes them again.
    #[test]
    fn the_dealer_opens_through_the_bars_panel() {
        use super::super::main_button::{self, NnMainButton};
        use neuron_client::ui::tree::PostedCommand;
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        main_button::system_init(&mut ui, &mut bar, true, true);
        let bar = ui.find_by_name(main_button::CLASS).expect("the bar");
        ui.cursor_drawn = true;
        let mut gates = main_button::gates(&ui, Some(bar));
        gates.docked = true;
        main_button::set_gates(&mut ui, Some(bar), gates);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let to_bar = |ui: &mut Ui, msg: u32| {
            ui.with_widget(bar, false, |w, ui| {
                w.as_any_mut()
                    .downcast_mut::<NnMainButton>()
                    .expect("the bar")
                    .on_event(ui, bar, msg)
            })
        };
        let inventory =
            open_dealer(&mut ui, button, 1, 0, &InventoryInput::default()).expect("NN_Inventory");
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        let mut posted = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(p) = r.downcast::<PostedCommand>() {
                posted.push(p.command);
            }
        });
        assert_eq!(posted, [0x66], "the inventory's open posts 0x66");
        assert!(to_bar(&mut ui, 0x66), "the bar opens the panel");
        for _ in 0..60 {
            ui.update_all(1.0 / 30.0);
        }
        let offset = ui.win_control(button).expect("the button").offset;
        assert_eq!(
            [offset.x, offset.y, offset.z].map(f32::to_bits),
            [0, 0xbd99_9998, 0xbfa0_0000],
            "the info card's target as the slide leaves it (r1's commodity-trader)"
        );
        assert_eq!(
            ui.node(button).map(|n| n.position),
            Some(DEALER_PANEL_ORIGIN),
            "at the panel's origin"
        );
        assert!(ui.node(dealer).is_some_and(|n| n.flags & VISIBLE != 0));
        assert!(to_bar(&mut ui, 0x10), "the cancel stack's close");
        for _ in 0..60 {
            ui.update_all(1.0 / 30.0);
        }
        assert!(!ui.contains(inventory), "the inventory closed");
        assert!(!ui.contains(dealer), "the dealer deleted with it");
        assert_eq!(ui.find_by_name(DEALER), None);
    }

    /// A filter's own click (`ButtonControl::Activate` telling the window
    /// 0x26 while the button's method runs): `UpdateFilterButtons` selects
    /// the clicked filter (bit 0x40) and clears the others, as the
    /// reference's `SetProperty(0xc)` does inside the call (port-k1's
    /// `cargo-commodities`, D347).
    #[test]
    fn a_filters_own_click_selects_it() {
        use neuron_client::ui::controls::button::ButtonWidget;
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let input = InventoryInput {
            ship_arch_id: 1,
            ..InventoryInput::default()
        };
        let inventory = open_own(&mut ui, button, &input).expect("NN_Inventory");
        open_window(&mut ui, inventory);
        let bits = |ui: &Ui, n: Option<NodeId>| {
            n.and_then(|n| ui.node(n)?.widget()?.button_control().map(|b| b.bits))
        };
        let window = ui.widget::<NnInventory>(inventory).unwrap();
        assert_eq!(window.mode, 0);
        let (commodity, weapons) = (window.filter_commodity, window.filter_weapons);
        assert_eq!(bits(&ui, weapons), Some(0x48));
        assert_eq!(bits(&ui, commodity), Some(0x08));
        let id = commodity.expect("the commodity filter");
        ui.with_widget(id, (), |w, ui| {
            w.as_any_mut()
                .downcast_mut::<ButtonWidget>()
                .expect("a button")
                .button
                .activate(ui, id);
        });
        assert_eq!(ui.widget::<NnInventory>(inventory).unwrap().mode, 4);
        assert_eq!(bits(&ui, commodity), Some(0x48), "selected");
        assert_eq!(bits(&ui, weapons), Some(0x08));
    }

    /// The inventory's filter sets both windows' mode (the equipment
    /// dealer's has none); a row's hover sets
    /// the hovered item and leaving clears it; the scroll sets the first
    /// row; the close button closes the bar's panel, whose close takes the
    /// windows apart.
    #[test]
    fn the_filters_hover_scroll_and_close_reach_the_windows() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let inventory =
            open_dealer(&mut ui, button, 3, 0, &InventoryInput::default()).expect("NN_Inventory");
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        panel_opened(&mut ui, button, DEALER_PANEL_ORIGIN, inventory);
        fn get(ui: &Ui, id: NodeId) -> &NnInventory {
            ui.widget::<NnInventory>(id).expect("a window")
        }

        let filter = get(&ui, inventory).filter_weapons;
        assert_eq!(click(&mut ui, inventory, filter), 0);
        assert_eq!(get(&ui, inventory).mode, 0);
        assert_eq!(get(&ui, dealer).mode, 0, "the dealer follows");
        let filter = get(&ui, inventory).filter_equipment;
        click(&mut ui, inventory, filter);
        assert_eq!(get(&ui, inventory).mode, 2);
        assert_eq!(get(&ui, dealer).mode, 2);

        let first = get(&ui, inventory).rows[1].button.expect("a row");
        for (msg, hovered) in [(0x2c, 1), (0x2d, -1)] {
            ui.property(
                inventory,
                Property::FromChild {
                    msg,
                    from: first,
                    value: 0,
                },
            );
            assert_eq!(get(&ui, inventory).hover_index, hovered);
        }
        let scroll = get(&ui, inventory).inventory_scroll.expect("the scroll");
        ui.property(inventory, Property::ScrollChanged(scroll, 3));
        assert_eq!(get(&ui, inventory).first_row, 3);

        let close = get(&ui, dealer).close_button;
        assert_eq!(click(&mut ui, dealer, close), 1);
        for _ in 0..60 {
            ui.update_all(1.0 / 30.0);
        }
        assert!(!ui.contains(inventory), "the inventory closed");
        assert!(
            ui.node(dealer).is_none_or(|n| n.flags & VISIBLE == 0),
            "the dealer hidden"
        );
    }

    /// PT208: a scroll bar's arrow held down takes the rows along, in the
    /// dealer's window and in the player's beside it.
    #[test]
    fn a_held_scroll_arrow_takes_the_dealers_rows_along() {
        use neuron_client::ui::controls::scroll::UiScroll;
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let inventory =
            open_dealer(&mut ui, button, 3, 0, &InventoryInput::default()).expect("NN_Inventory");
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        panel_opened(&mut ui, button, DEALER_PANEL_ORIGIN, inventory);
        ui.frame_time = 1.0 / 30.0;
        for window in [dealer, inventory] {
            let get = |ui: &Ui| {
                ui.widget::<NnInventory>(window)
                    .expect("a window")
                    .first_row
            };
            let scroll = ui.widget::<NnInventory>(window).unwrap().inventory_scroll;
            let scroll = scroll.expect("the scroll");
            let mut rows = Vec::new();
            for frame in 0..4 {
                // More rows than the window has.
                ui.property(scroll, Property::ScrollRange(0, 30));
                ui.node_mut(scroll).unwrap().flags |= 3;
                if frame == 0 {
                    let hold = ui.widget_mut::<UiScroll>(scroll).unwrap();
                    (hold.drag_part, hold.repeat_timer) = (1, -0.1);
                }
                // The bar's own draw would close the panel here.
                ui.draw_node(window, &mut neuron_client::ui::tree::QuadHost::default());
                rows.push(get(&ui));
            }
            assert_eq!(rows, [1, 2, 3, 4]);
            ui.widget_mut::<UiScroll>(scroll).unwrap().drag_part = -1;
        }
    }

    /// `ShowInfoCard`'s item mode: an archetype with a stat table fills the
    /// three panes (the card, the labels under the header, the values);
    /// one without a table gets the single card with a line break after
    /// its texts (D2013).
    #[test]
    fn an_items_stats_fill_the_info_cards_panes() {
        use super::super::equip_stats::{EquipStats, MAX_LINES, StatLine, StatValue};
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let _ = open_dealer(&mut ui, button, 3, 0, &InventoryInput::default());
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        let mut lines = [None; MAX_LINES];
        lines[0] = Some(StatLine {
            label: 0x395,
            value: StatValue::Int(3),
        });
        lines[1] = Some(StatLine {
            label: 0x6d3,
            value: StatValue::Float2(4.0),
        });
        let show = |ui: &mut Ui, arch: u32, stats: EquipStats| {
            ui.with_widget(dealer, (), |w, ui| {
                let d = w
                    .as_any_mut()
                    .downcast_mut::<NnInventory>()
                    .expect("a window");
                d.show_info_card(
                    ui,
                    arch,
                    0,
                    InfoCardTexts {
                        stats,
                        ..InfoCardTexts::default()
                    },
                );
            });
        };
        let content = |ui: &Ui, pane: Option<NodeId>| {
            ui.widget::<RichTextWin>(pane.expect("a pane"))
                .expect("a rich text window")
                .content
                .nodes
                .clone()
        };
        let visible = |ui: &Ui, pane: Option<NodeId>| {
            ui.node(pane.expect("a pane"))
                .is_some_and(|n| n.flags & VISIBLE != 0)
        };
        show(&mut ui, 0x100, EquipStats::Table { lines });
        let d = ui.widget::<NnInventory>(dealer).expect("the dealer");
        let (facts, stats, values, info) = (
            d.info_card_facts,
            d.info_card_stats,
            d.info_card_values,
            d.info_card_info,
        );
        assert!(visible(&ui, facts) && visible(&ui, stats) && visible(&ui, values));
        assert!(!visible(&ui, info), "the single card gives way");
        let text = |s: &str| RdlNode::Text(s.encode_utf16().collect());
        assert_eq!(
            content(&ui, values),
            [
                RdlNode::Style(CARD_STYLE),
                text(" "),
                RdlNode::Paragraph,
                text("3"),
                RdlNode::Paragraph,
                text("4.00"),
                RdlNode::Paragraph,
            ]
        );
        assert_eq!(
            content(&ui, stats),
            [
                RdlNode::Style(STATS_HEADER_STYLE),
                text(" "),
                RdlNode::Paragraph,
                RdlNode::Style(CARD_STYLE),
                text(" "),
                RdlNode::Paragraph,
                text(" "),
                RdlNode::Paragraph,
            ],
            "the header, then a line per label (no catalogs: empty labels, \
             which a blank line's space stands for)"
        );

        show(&mut ui, 0x101, EquipStats::Plain);
        assert!(visible(&ui, info) && !visible(&ui, facts));
        assert_eq!(
            content(&ui, info),
            [RdlNode::Style(CARD_STYLE), text(" "), RdlNode::Paragraph]
        );
    }

    /// `NN_Dealer::NN_Dealer`'s tail: opening a dealer asks for the rank
    /// refresh in single player and for the player's statistics otherwise.
    #[test]
    fn opening_a_dealer_asks_for_the_rank_or_the_statistics() {
        for single_player in [true, false] {
            let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
            crate::neuronet::register(&mut ui.factory);
            let mut bar = None;
            super::super::main_button::system_init(&mut ui, &mut bar, true, true);
            let button = ui
                .find_by_name(b"NNInventoryButton")
                .expect("the bar's inventory button");
            let input = InventoryInput {
                single_player,
                ..InventoryInput::default()
            };
            open_dealer(&mut ui, button, 1, 0, &input).expect("NN_Inventory");
            let mut asked = Vec::new();
            ui.drain_requests(&mut |_, r| {
                if let Ok(r) = r.downcast::<crate::client::ClientRequest>() {
                    match *r {
                        crate::client::ClientRequest::RequestRankRefresh => asked.push("rank"),
                        crate::client::ClientRequest::RequestPlayerStats => asked.push("stats"),
                        _ => {}
                    }
                }
            });
            assert_eq!(asked, [if single_player { "rank" } else { "stats" }]);
        }
    }

    /// A commodity dealer's row click selects the row at the first row's
    /// offset, resets the quantity to 1, puts the partner on the cargo
    /// filter and clears its selection; the quantity slider sets the
    /// quantity, never below 0.
    #[test]
    fn a_dealer_row_click_selects_it_and_the_slider_sets_the_quantity() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let inventory =
            open_dealer(&mut ui, button, 1, 0, &InventoryInput::default()).expect("NN_Inventory");
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        panel_opened(&mut ui, button, DEALER_PANEL_ORIGIN, inventory);
        fn get(ui: &Ui, id: NodeId) -> &NnInventory {
            ui.widget::<NnInventory>(id).expect("a window")
        }
        if let Some(i) = ui.widget_mut::<NnInventory>(inventory) {
            i.mode = 0;
            i.selected_index = 3;
        }
        if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
            d.first_row = 1;
            d.field_988 = 7;
            d.field_984 = true;
        }
        let row = get(&ui, dealer).rows[2].button;
        click(&mut ui, dealer, row);
        let d = get(&ui, dealer);
        assert_eq!((d.selected_index, d.field_988, d.field_984), (3, 1, false));
        let i = get(&ui, inventory);
        assert_eq!(
            (i.mode, i.selected_index),
            (4, -1),
            "the partner on cargo, unselected"
        );

        let slider = get(&ui, dealer)
            .dealer_controls
            .quantity_slider
            .expect("the quantity slider");
        ui.property(dealer, Property::ScrollChanged(slider, 5));
        assert_eq!(get(&ui, dealer).field_988, 5);
        ui.property(dealer, Property::ScrollChanged(slider, -2));
        assert_eq!(get(&ui, dealer).field_988, 0);
    }

    /// A purchase lowers the stock by the count (capped by the stock) and
    /// asks the server to sell it, adds it to the bay and pays for it; a
    /// good out of stock asks nothing.
    #[test]
    fn a_purchase_lowers_the_stock_and_asks_the_server() {
        use game_sim::protocol::ClientMessage;
        let mut market = client_market::ClientMarket::new();
        market.insert(
            9,
            client_market::ClientMarketGood {
                info: game_sim::data::base::MarketGood {
                    good_id: 9,
                    price: 20.0,
                    min_inventory: 0,
                    max_inventory: 0,
                    transaction: game_sim::data::base::TransactionType::BUY_AND_SELL,
                    min_level: 0.0,
                    min_rep: -1.0,
                },
                stock: 3,
                price_scale: 1.0,
            },
        );
        let buy = DealerBuy {
            good_id: 9,
            arch_id: 90,
            count: 5,
            package_price: 20,
            placement: BuyPlacement::Hold,
            voice: None,
            weapon_group: false,
            ammo: None,
        };
        let messages = buy_messages(&mut market, 7, &buy);
        assert_eq!(market[&9].stock, 0, "capped by the stock");
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0], client_market::buy_request(7, 9, 3));
        let ClientMessage::ReqAddItem(add) = &messages[1] else {
            panic!("the hold's item");
        };
        assert_eq!((add.arch_id, add.count, add.mounted), (90, 3, 0));
        assert_eq!(add.hardpoint, b"BAY\0");
        let ClientMessage::ReqChangeCash(cash) = &messages[2] else {
            panic!("the payment");
        };
        assert_eq!(cash.value, -60);
        assert!(buy_messages(&mut market, 7, &buy).is_empty(), "none left");
    }

    fn stocked(market: &mut client_market::ClientMarket, good_id: u32, stock: i32) {
        market.insert(
            good_id,
            client_market::ClientMarketGood {
                info: game_sim::data::base::MarketGood {
                    good_id,
                    price: 20.0,
                    min_inventory: 0,
                    max_inventory: 0,
                    transaction: game_sim::data::base::TransactionType::BUY_AND_SELL,
                    min_level: 0.0,
                    min_rep: -1.0,
                },
                stock,
                price_scale: 1.0,
            },
        );
    }

    /// A purchase on a hardpoint adds one item there, mounted; its
    /// ammunition package buys what the market has of the package, and
    /// what fits the hold (the gun on its hardpoint taking none) and the
    /// ammunition limit goes into the hold.
    #[test]
    fn a_mounted_purchase_and_its_ammunition_package() {
        use game_sim::protocol::ClientMessage;
        let mut market = client_market::ClientMarket::new();
        stocked(&mut market, 9, 3);
        stocked(&mut market, 11, 40);
        let mut buy = DealerBuy {
            good_id: 9,
            arch_id: 90,
            count: 2,
            package_price: 20,
            placement: BuyPlacement::Hardpoint(b"HpWeapon01".to_vec()),
            voice: None,
            weapon_group: false,
            ammo: Some(AmmoPackage {
                arch_id: 110,
                good_id: 11,
                count: 50,
                volume: Some(0.5),
                gun_volume: 3.0,
                hold_size: 20.0,
                cargo_used: 5.0,
                room: 25,
            }),
        };
        let messages = buy_messages(&mut market, 7, &buy);
        let ClientMessage::ReqAddItem(add) = &messages[1] else {
            panic!("the item");
        };
        assert_eq!((add.count, add.mounted), (1, 1));
        assert_eq!(add.hardpoint, b"HpWeapon01\0");
        let ClientMessage::ReqChangeCash(cash) = &messages[2] else {
            panic!("the payment");
        };
        assert_eq!(cash.value, -40, "the count paid");
        assert_eq!(messages[3], client_market::buy_request(7, 11, 40));
        assert_eq!(market[&11].stock, 0);
        // (20 - 5) / 0.5 = 30 fits, the 40 bought cap it, the limit's room
        // of 25 takes it.
        let ClientMessage::ReqAddItem(ammo) = &messages[4] else {
            panic!("the ammunition");
        };
        assert_eq!((ammo.arch_id, ammo.count, ammo.mounted), (110, 25, 0));

        // Into the hold the gun's volume comes first: (20 - 5 - 1 * 3) /
        // 0.5 = 24; no ammunition left on the market buys none.
        stocked(&mut market, 9, 3);
        buy.placement = BuyPlacement::Hold;
        buy.count = 1;
        let messages = buy_messages(&mut market, 7, &buy);
        assert_eq!(messages.len(), 3, "no ammunition in stock: {messages:?}");
        stocked(&mut market, 11, 40);
        let messages = buy_messages(&mut market, 7, &buy);
        let ClientMessage::ReqAddItem(ammo) = &messages[4] else {
            panic!("the ammunition");
        };
        assert_eq!(ammo.count, 24);
        // Mounted cargo: one into the bay, mounted.
        buy.placement = BuyPlacement::MountedCargo;
        buy.ammo = None;
        let messages = buy_messages(&mut market, 7, &buy);
        let ClientMessage::ReqAddItem(add) = &messages[1] else {
            panic!("the item");
        };
        assert_eq!((add.count, add.mounted), (1, 1));
        assert_eq!(add.hardpoint, b"BAY\0");
    }

    #[test]
    fn mount_sounds_follow_the_class() {
        assert_eq!(mount_sound_slot(0x11), Some(0x12));
        assert_eq!(mount_sound_slot(0xe), Some(0x15));
        assert_eq!(mount_sound_slot(0xc), Some(0x13));
        assert_eq!(mount_sound_slot(0x1f), Some(0x14));
        assert_eq!(mount_sound_slot(0x14), Some(0x16));
        assert_eq!(mount_sound_slot(0x22), None);
    }

    fn cargo(id: u16, arch_id: u32, filter_mode: i32, class_type: u32) -> LoadoutRow {
        LoadoutRow {
            id,
            view: StockedGood {
                arch_id,
                filter_mode,
                equipment: Some(super::super::market::EquipmentView {
                    class_type,
                    ..Default::default()
                }),
                arch_good: Some(super::super::market::ArchGoodView {
                    id: arch_id + 1000,
                    ..Default::default()
                }),
                ..StockedGood::default()
            },
            count: 3,
            health: 1.0,
            equipped: false,
            mission: false,
            has_launcher: false,
            ammo: None,
            hardpoint: None,
            owner: RowOwner::None,
        }
    }

    /// `ShowShipPackage`: only the ship dealer asks the client for the
    /// package, with no ship until it resolves and the partner's filter;
    /// the answer shows the hull with the package's addons on the hull's
    /// model, keeps the package and the hull's price.
    #[test]
    fn the_ship_dealer_shows_the_packages_hull_and_addons() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let mut partner = NnInventory::new_inventory();
        partner.mode = 2;
        let partner_id = ui.alloc(Some(Box::new(partner)));
        let view = ui.alloc(Some(Box::new(ShipViewControl::default())));
        let mut dealer = NnInventory::new_dealer();
        dealer.trade_mode = 3;
        dealer.inventory = Some(partner_id);
        dealer.ship_view = Some(view);
        dealer.ship_arch_id = 5;
        let id = ui.alloc(Some(Box::new(dealer)));
        let requests = |ui: &mut Ui| {
            let mut asked = Vec::new();
            ui.drain_requests(&mut |_, r| {
                if let Ok(r) = r.downcast::<crate::client::ClientRequest>() {
                    asked.push(*r);
                }
            });
            asked
        };
        let _ = with_window(&mut ui, Some(id), |d, ui, id| {
            d.show_ship_package(ui, id, 77)
        });
        assert!(
            requests(&mut ui).is_empty(),
            "the equipment dealer shows none"
        );
        assert_eq!(ui.widget::<NnInventory>(id).unwrap().ship_arch_id, 5);

        ui.widget_mut::<NnInventory>(id).unwrap().trade_mode = 2;
        let _ = with_window(&mut ui, Some(id), |d, ui, id| {
            d.show_ship_package(ui, id, 77)
        });
        assert_eq!(
            requests(&mut ui),
            [crate::client::ClientRequest::ShipPackage {
                window: id,
                good_id: 77
            }]
        );
        let d = ui.widget::<NnInventory>(id).unwrap();
        assert_eq!(
            (d.ship_arch_id, d.mode),
            (0, 2),
            "no ship yet, the partner's filter"
        );

        let mut gun = cargo(1, 30, 0, 0x11);
        gun.hardpoint = Some(b"HpWeapon01".to_vec());
        gun.equipped = true;
        if let Some(g) = gun.view.arch_good.as_mut() {
            g.visual_attachment = true;
        }
        let bay = cargo(2, 31, 3, 7);
        set_ship_package(
            &mut ui,
            id,
            ShipPackage {
                good_id: 77,
                ship_arch_id: 9,
                model: Rc::new(super::super::ship_hardpoints::ShipModel {
                    ship_arch_id: 9,
                    legal: vec![(0x0f, vec![b"HpWeapon01".to_vec()])],
                    names: vec![b"HpWeapon01".to_vec()],
                    ..Default::default()
                }),
                addons: vec![gun, bay],
                hull_price: 12_000,
                hold_size: 10.0,
                nanobot_limit: -1,
                battery_limit: -1,
            },
        );
        let d = ui.widget::<NnInventory>(id).unwrap();
        assert_eq!((d.field_97c, d.ship_arch_id, d.field_9f8), (77, 9, 12_000));
        let mut ids: Vec<u16> = d.ship_loadout.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2], "the package's addons are the dealer's list");
        let hardpoints = ui.widget::<ShipViewControl>(view).unwrap();
        assert_eq!(
            hardpoints.hardpoints.summary(),
            [(b"HpWeapon01".to_vec(), true)],
            "the gun on the hull's hardpoint"
        );

        // The ship dealer lists every item of the package whatever the
        // filter, the mounted gun too (`RefreshItemList` with every mode).
        // Its selection (`GetSelectedItem`) counts every filter but, as the
        // reference's does, still leaves out a mounted item in the
        // equipment filter (mode 2): row 0 selects the bay's item.
        let _ = with_window(&mut ui, Some(id), |d, ui, _| {
            let mut counter = 0;
            d.fill_loadout_rows(ui, &mut counter);
            assert_eq!(counter, 2, "the gun and the bay's item");
            d.selected_index = 0;
            assert_eq!(d.selected_loadout_item(ui).map(|r| r.id), Some(2));
            d.selected_index = 1;
            assert_eq!(d.selected_loadout_item(ui), None);
        });
    }

    /// `find_matching_cargo`: a combinable good's first item; otherwise
    /// the unmounted item of the best health, the first of equal ones.
    /// The hold counts the cargo bay's items only.
    #[test]
    fn the_matching_cargo_and_the_hold_read_the_windows_list() {
        let mut worn = cargo(1, 30, 3, 7);
        worn.health = 0.5;
        worn.count = 2;
        let mut fresh = cargo(2, 30, 3, 7);
        fresh.count = 4;
        let mut twin = cargo(3, 30, 3, 7);
        twin.count = 9;
        let mut mounted = cargo(4, 30, 3, 7);
        mounted.equipped = true;
        mounted.hardpoint = Some(b"HpWeapon01".to_vec());
        mounted.count = 1;
        let rows = vec![mounted.clone(), worn.clone(), fresh, twin];
        assert_eq!(
            carried_count(&rows, 30),
            4,
            "the best health, the first of equal ones"
        );
        assert_eq!(carried_count(&rows, 31), 0);
        let mut given = rows.clone();
        given[2].mission = true;
        assert_eq!(carried_count(&given, 30), 9, "a mission's item left out");
        let mut combinable = rows.clone();
        for r in &mut combinable {
            if let Some(g) = r.view.arch_good.as_mut() {
                g.combinable = true;
            }
        }
        assert_eq!(
            carried_count(&combinable, 30),
            1,
            "a combinable good's first item"
        );
        let mut volumes = rows;
        for r in &mut volumes {
            if let Some(e) = r.view.equipment.as_mut() {
                e.volume = 0.5;
            }
        }
        // 2 + 4 + 9 items in the bay at 0.5; the mounted one does not count.
        assert_eq!(cargo_occupied(&volumes), 7.5);
    }

    /// A market of `(good, price)` at scale 1.
    fn priced(goods: &[(u32, f32)]) -> MarketView {
        let mut market = client_market::ClientMarket::new();
        for &(good, price) in goods {
            market.insert(
                good,
                client_market::ClientMarketGood {
                    info: game_sim::data::base::MarketGood {
                        good_id: good,
                        price,
                        min_inventory: 0,
                        max_inventory: 0,
                        transaction: game_sim::data::base::TransactionType::BUY_AND_SELL,
                        min_level: 0.0,
                        min_rep: -1.0,
                    },
                    stock: 1,
                    price_scale: 1.0,
                },
            );
        }
        MarketView {
            market,
            ..MarketView::default()
        }
    }

    /// `NnLoadoutResaleValue`: a held, non-commodity, non-combinable item
    /// at the used-goods rate times its count and health; anything else
    /// at its price times its count; an item without a good is free.
    #[test]
    fn the_loadout_sells_back_at_the_used_goods_rate() {
        let market = priced(&[(1030, 1000.0), (1031, 50.0)]);
        let mut gun = cargo(1, 30, 0, 0x11);
        gun.count = 1;
        gun.health = 0.5;
        let mut ore = cargo(2, 31, 4, 0);
        ore.count = 4;
        let mut loose = cargo(3, 30, 0, 0x11);
        loose.count = 2;
        loose.view.arch_good = None;
        let rows = [gun.clone(), ore, loose];
        // Held: ftol(1000 * 0.3 + 0.499999) = 300, times 1 * 0.5; the
        // commodity at 50 * 4.
        assert_eq!(
            loadout_resale_value(&rows, None, Some(&[1]), &market),
            150 + 200
        );
        // Not held: the gun at its full price.
        assert_eq!(
            loadout_resale_value(&rows, None, Some(&[]), &market),
            1000 + 200
        );
    }

    /// The ship dealer's price lines: the ship's price is the hull's less
    /// the package's loadout plus the player's; a cost above the credits
    /// hides the continue button and names the shortfall (ids 0x630).
    #[test]
    fn the_ship_dealer_prices_the_ship_and_names_the_shortfall() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let input = InventoryInput {
            ship_arch_id: 7,
            credits: 1000,
            market: Some(Rc::new(priced(&[(1030, 100.0)]))),
            ..InventoryInput::default()
        };
        let inventory = open_dealer(&mut ui, button, 2, 0, &input).expect("NN_Inventory");
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        // The package's own gun.
        let mut gun = cargo(1, 30, 0, 0x11);
        gun.count = 1;
        gun.owner = RowOwner::Inventory;
        if let Some(i) = ui.widget_mut::<NnInventory>(inventory) {
            i.ship_loadout = vec![gun];
        }
        let shown = |ui: &Ui, id: Option<NodeId>| {
            ui.node(id.expect("the control"))
                .is_some_and(|n| n.flags & VISIBLE != 0)
        };
        let lines = |ui: &mut Ui, hull: i32| {
            let _ = with_window(ui, Some(dealer), |d, ui, _| {
                d.field_9f8 = hull;
                d.ship_dealer_lines(ui);
            });
            ui.widget::<NnInventory>(dealer).unwrap().dealer_controls
        };
        let c = lines(&mut ui, 800);
        assert!(shown(&ui, c.continue_button), "900 is affordable");
        let c = lines(&mut ui, 1500);
        assert!(!shown(&ui, c.continue_button), "1600 is not");
        assert!(!shown(&ui, c.continue_text));
    }

    /// `BuyShip`'s calls, in order: the package bought, the groups whole,
    /// the cash less the cost, the new list, the hull and its health.
    #[test]
    fn the_ship_purchase_sends_the_new_ship() {
        use game_sim::protocol::ClientMessage;
        use game_sim::protocol::records::CollisionGroup;
        let mut gun = cargo(1, 30, 0, 0x11);
        gun.hardpoint = Some(b"HpWeapon01".to_vec());
        gun.equipped = true;
        let purchase = ShipPurchase {
            good_id: 77,
            loadout: vec![loadout_record(&gun), loadout_record(&cargo(2, 31, 4, 0))],
            ship_arch_id: 9,
            cost: 900,
        };
        assert_eq!(purchase.loadout[0].hardpoint, b"HpWeapon01\0");
        assert!(purchase.loadout[1].hardpoint.is_empty(), "the cargo bay");
        let messages = ship_purchase_messages(
            &purchase,
            5,
            1000,
            &[CollisionGroup {
                id: 3,
                health: 0.25,
            }],
        );
        let [buy, groups, cash, list, arch, hull] = &messages[..] else {
            panic!("six calls: {messages:?}");
        };
        assert_eq!(*buy, client_market::buy_request(5, 77, 1));
        let ClientMessage::ReqCollisionGroups(g) = groups else {
            panic!("{groups:?}");
        };
        assert_eq!(g.groups, [CollisionGroup { id: 3, health: 1.0 }]);
        assert!(matches!(cash, ClientMessage::ReqSetCash(c) if c.value == 100));
        assert!(matches!(list, ClientMessage::ReqEquipment(l) if l.records == purchase.loadout));
        assert!(matches!(arch, ClientMessage::ReqShipArch(a) if a.value == 9));
        assert!(matches!(hull, ClientMessage::ReqHullStatus(h) if h.value == 1.0));
    }

    /// The ship dealer's way back closes the bar's panel and asks the
    /// NavBar to open its ship dealer tab (`NavBarOpenButton(7)`), which
    /// the base frame runs.
    #[test]
    fn the_back_button_returns_to_the_ship_dealer() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        crate::base::nav_bar::register(&mut ui.factory);
        let bar_node = crate::base::nav_bar::ensure(&mut ui).expect("the NavBar");
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let input = InventoryInput {
            ship_arch_id: 7,
            ..InventoryInput::default()
        };
        let _ = open_dealer(&mut ui, button, 2, 0, &input).expect("NN_Inventory");
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        let answer = with_window(&mut ui, Some(dealer), |d, ui, id| {
            let from = d
                .dealer_controls
                .back_to_ship_dealer
                .expect("the back button with a ship");
            d.click(ui, id, from)
        });
        assert_eq!(answer, Some(1));
        let mut due = None;
        ui.with_widget(bar_node, (), |w, _| {
            due = w
                .as_any_mut()
                .downcast_mut::<crate::base::nav_bar::NavBar>()
                .and_then(|n| n.open_button_due);
        });
        assert_eq!(due, Some(7));
    }

    /// The ship dealer's continue: a cost above the credits asks only for
    /// the "not_enough_money" voice; within them the purchase (the
    /// partner's list on the dealer's hull), both lists emptied and
    /// `HudPostCommand(0x6b)`; without a ship of the player's, nothing is
    /// bought.
    #[test]
    fn the_continue_button_buys_the_ship() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let input = InventoryInput {
            ship_arch_id: 7,
            credits: 1000,
            market: Some(Rc::new(priced(&[(1030, 100.0)]))),
            ..InventoryInput::default()
        };
        let inventory = open_dealer(&mut ui, button, 2, 0, &input).expect("NN_Inventory");
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        let mut gun = cargo(1, 30, 0, 0x11);
        gun.count = 1;
        gun.owner = RowOwner::Inventory;
        let drain = |ui: &mut Ui| {
            let mut asked = Vec::new();
            let mut posted = Vec::new();
            ui.drain_requests(
                &mut |_, r| match r.downcast::<crate::client::ClientRequest>() {
                    Ok(r) => asked.push(*r),
                    Err(r) => {
                        if let Ok(p) = r.downcast::<neuron_client::ui::tree::PostedCommand>() {
                            posted.push(p.command);
                        }
                    }
                },
            );
            (asked, posted)
        };
        let click = |ui: &mut Ui, hull: i32, gun: &LoadoutRow| {
            if let Some(i) = ui.widget_mut::<NnInventory>(inventory) {
                i.ship_loadout = vec![gun.clone()];
            }
            let _ = drain(ui);
            let _ = with_window(ui, Some(dealer), |d, ui, id| {
                d.field_9f8 = hull;
                d.field_97c = 77;
                d.ship_arch_id = 9;
                d.field_98c = false;
                let from = d
                    .dealer_controls
                    .continue_button
                    .expect("the continue button");
                d.click(ui, id, from)
            });
            drain(ui)
        };
        let (asked, posted) = click(&mut ui, 1500, &gun);
        assert_eq!(
            asked,
            [crate::client::ClientRequest::NnVoice(
                neuron_core::id::create_id(b"not_enough_money")
            )]
        );
        assert!(posted.is_empty());
        assert_eq!(
            ui.widget::<NnInventory>(inventory)
                .unwrap()
                .ship_loadout
                .len(),
            1
        );

        let (asked, posted) = click(&mut ui, 800, &gun);
        assert_eq!(
            asked,
            [crate::client::ClientRequest::BuyShip(ShipPurchase {
                good_id: 77,
                loadout: vec![loadout_record(&gun)],
                ship_arch_id: 9,
                cost: 900,
            })]
        );
        assert_eq!(posted, [0x6b]);
        assert!(
            ui.widget::<NnInventory>(inventory)
                .unwrap()
                .ship_loadout
                .is_empty()
        );
        assert!(
            ui.widget::<NnInventory>(dealer)
                .unwrap()
                .ship_loadout
                .is_empty()
        );

        if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
            d.input.ship_arch_id = 0;
        }
        let (asked, _) = click(&mut ui, 800, &gun);
        assert!(
            !asked
                .iter()
                .any(|r| matches!(r, crate::client::ClientRequest::BuyShip(_))),
            "no ship, no purchase"
        );
    }

    /// `NnShipResaleValue`: the price times the groups' mean health and the
    /// hull's, truncated, times 0.8, truncated; no groups count as whole.
    #[test]
    fn the_ships_trade_in_follows_its_condition() {
        assert_eq!(ship_resale_value(10_000.0, 1.0, &[]), 8000);
        assert_eq!(ship_resale_value(10_000.0, 0.5, &[1.0, 0.5]), 3000);
        assert_eq!(ship_resale_value(999.9, 1.0, &[]), 799);
    }

    /// `add_equipment_item` on rows: a combinable good joins its first row
    /// of the archetype (healths joined as the list does), anything else
    /// goes after.
    #[test]
    fn a_combinable_row_joins_its_stack() {
        let mut ore = cargo(1, 31, 4, 0);
        if let Some(g) = ore.view.arch_good.as_mut() {
            g.combinable = true;
        }
        let mut rows = vec![ore.clone()];
        let mut more = ore.clone();
        more.id = 2;
        more.count = 2;
        add_equipment_row(&mut rows, more);
        assert_eq!((rows.len(), rows[0].count), (1, 5));
        let gun = cargo(3, 30, 0, 0x11);
        add_equipment_row(&mut rows, gun.clone());
        add_equipment_row(&mut rows, gun);
        assert_eq!(rows.len(), 3, "a gun does not stack");
    }

    /// `RestorePlayerShipView`: the partner shows the package's hull and
    /// takes the player's equipment, the most expensive first, the gun onto
    /// the hull's free hardpoint and the cargo into the hold; the dealer
    /// keeps what did not move, and takes the player's trade-in.
    #[test]
    fn the_partner_takes_the_players_equipment_onto_the_new_hull() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let partner_view = ui.alloc(Some(Box::new(ShipViewControl::default())));
        let dealer_view = ui.alloc(Some(Box::new(ShipViewControl::default())));
        let mut gun = cargo(1, 30, 0, 0x11);
        gun.count = 1;
        gun.hardpoint = Some(b"HpOld".to_vec());
        gun.equipped = true;
        gun.view.mount.hp_class = 0x0f;
        let mut ore = cargo(2, 31, 4, 0);
        if let Some(e) = ore.view.equipment.as_mut() {
            e.volume = 1.0;
        }
        let mut big = cargo(3, 32, 4, 0);
        big.count = 20;
        if let Some(e) = big.view.equipment.as_mut() {
            e.volume = 1.0;
        }
        let mut partner = NnInventory::new_inventory();
        partner.ship_view = Some(partner_view);
        partner.input.loadout = vec![gun, ore, big];
        partner.input.ship_trade_in = 4321;
        partner.input.market = Some(Rc::new(priced(&[(1030, 500.0), (1031, 10.0), (1032, 1.0)])));
        let partner_id = ui.alloc(Some(Box::new(partner)));
        let mut dealer = NnInventory::new_dealer();
        dealer.trade_mode = 2;
        dealer.field_98c = true;
        dealer.inventory = Some(partner_id);
        dealer.ship_view = Some(dealer_view);
        let dealer_id = ui.alloc(Some(Box::new(dealer)));
        if let Some(p) = ui.widget_mut::<NnInventory>(partner_id) {
            p.dealer = Some(dealer_id);
        }
        set_ship_package(
            &mut ui,
            dealer_id,
            ShipPackage {
                good_id: 77,
                ship_arch_id: 9,
                model: Rc::new(super::super::ship_hardpoints::ShipModel {
                    ship_arch_id: 9,
                    legal: vec![(0x0f, vec![b"HpWeapon01".to_vec()])],
                    names: vec![b"HpWeapon01".to_vec()],
                    ..Default::default()
                }),
                addons: Vec::new(),
                hull_price: 12_000,
                hold_size: 10.0,
                nanobot_limit: -1,
                battery_limit: -1,
            },
        );
        restore_player_ship_view(&mut ui, dealer_id);
        let p = ui.widget::<NnInventory>(partner_id).unwrap();
        assert_eq!(p.ship_arch_id, 9);
        let got: Vec<(u16, i32, Option<Vec<u8>>)> = p
            .ship_loadout
            .iter()
            .map(|r| (r.id, r.count, r.hardpoint.clone()))
            .collect();
        // The gun (500) first, the ore (10, 3 units), then 7 of the 20.
        assert_eq!(
            got,
            [
                (1, 1, Some(b"HpWeapon01".to_vec())),
                (2, 3, None),
                (3, 7, None)
            ]
        );
        let d = ui.widget::<NnInventory>(dealer_id).unwrap();
        let left: Vec<(u16, i32)> = d.ship_loadout.iter().map(|r| (r.id, r.count)).collect();
        assert_eq!(left, [(3, 13)], "the rest of the stack stays to be sold");
        assert_eq!((d.field_9fc, d.field_98c), (4321, false));
    }

    /// A dealer reads its partner's list: under the ammunition filter it
    /// sells a round only with a launcher for it there (`CanBuyGood`).
    #[test]
    fn the_dealer_reads_its_partners_list() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let mut partner = NnInventory::new_inventory();
        partner.mode = 1;
        let partner_id = ui.alloc(Some(Box::new(partner)));
        let mut dealer = NnInventory::new_dealer();
        dealer.trade_mode = 3;
        dealer.inventory = Some(partner_id);
        dealer.input.market = Some(Rc::new(MarketView {
            stocked: vec![StockedGood {
                good_id: 1041,
                arch_id: 41,
                filter_mode: 1,
                ..StockedGood::default()
            }],
            ..MarketView::default()
        }));
        assert!(!dealer.can_buy_good(&ui, 1041), "no launcher");
        let mut gun = cargo(1, 30, 0, 0x11);
        gun.ammo = Some(41);
        if let Some(p) = ui.widget_mut::<NnInventory>(partner_id) {
            p.ship_loadout = vec![gun];
        }
        assert!(dealer.can_buy_good(&ui, 1041), "the partner's gun fires it");
    }

    /// A window with the player's ship: two weapon hardpoints, a gun on
    /// the first and another gun in the bay, and a hold of `hold` units.
    fn armed_window(hold: f32) -> (Ui, NnInventory) {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let view = ui.alloc(Some(Box::new(ShipViewControl::default())));
        let mut window = NnInventory::new_inventory();
        window.ship_view = Some(view);
        window.ship_arch_id = 5;
        window.input.ship_arch_id = 5;
        window.input.hold_size = hold;
        let gun = |id: u16, hardpoint: Option<&[u8]>| {
            let mut row = cargo(id, 30, 0, 0x11);
            row.hardpoint = hardpoint.map(<[u8]>::to_vec);
            row.equipped = hardpoint.is_some();
            row.view.mount = super::super::ship_hardpoints::GoodMount {
                hp_class: 4,
                weapon_types: Some(vec![0x0f]),
                shield_types: None,
            };
            if let Some(e) = row.view.equipment.as_mut() {
                e.volume = 2.0;
            }
            if let Some(g) = row.view.arch_good.as_mut() {
                g.visual_attachment = true;
            }
            row
        };
        window.input.loadout = vec![gun(1, Some(b"HpWeapon01")), gun(2, None)];
        window.input.ship_model = Rc::new(super::super::ship_hardpoints::ShipModel {
            ship_arch_id: 5,
            legal: vec![(0x0f, vec![b"HpWeapon01".to_vec(), b"HpWeapon02".to_vec()])],
            names: vec![b"HpWeapon01".to_vec(), b"HpWeapon02".to_vec()],
            ..Default::default()
        });
        window.load_ship(&mut ui);
        let _ = window.with_ship_view(&mut ui, ShipHardpoints::build_list);
        (ui, window)
    }

    /// PT294: the view's hardpoint list is made with the window
    /// (`BuildHardpointList`), and the loads of the ship that follow (a
    /// dealer's opening, a sale) leave it.
    #[test]
    fn a_ship_loaded_again_keeps_its_hardpoint_rows() {
        let (mut ui, mut window) = armed_window(12.0);
        let rows = |ui: &Ui, window: &NnInventory| {
            let view = ui.widget::<ShipViewControl>(window.ship_view.unwrap());
            view.unwrap().hardpoints.list().to_vec()
        };
        let made = rows(&ui, &window);
        assert_eq!(made.len(), 2);
        window.load_ship(&mut ui);
        assert_eq!(rows(&ui, &window), made);
        window.mode = 0;
        window.selected_index = 0;
        let item = window.selected_loadout_item(&ui);
        assert_eq!(item.map(|i| i.id), Some(1), "the mounted gun's row");
    }

    fn card_requests(ui: &mut Ui) -> Vec<(u32, bool)> {
        let mut out = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                && let crate::client::ClientRequest::InfoCardTexts { arch, ship, .. } = *r
            {
                out.push((arch, ship));
            }
        });
        out
    }

    /// The list refresh shows the selected row's card: an empty
    /// hardpoint's class card, an item's archetype once the client has
    /// given its texts (asked once, in item mode), and with nothing
    /// selected the own window's ship card (asked in ship mode).
    #[test]
    fn the_selected_row_shows_its_card() {
        let (mut ui, mut window) = armed_window(12.0);
        window.mode = 0;
        window.own_id = window.ship_view;
        window.refresh_item_list(&mut ui);
        assert_eq!(card_requests(&mut ui), [(5, true)], "the ship card");
        let class = ui
            .widget::<ShipViewControl>(window.ship_view.unwrap())
            .unwrap()
            .hardpoints
            .list()[1]
            .class;
        window.selected_index = 1;
        window.refresh_item_list(&mut ui);
        assert_eq!(
            window.card_choice,
            Some(CardChoice::HpClass(class)),
            "the empty hardpoint"
        );
        assert_eq!(
            window.field_4ec,
            HP_CLASS_INFO_IDS[usize::try_from(class).unwrap()].cast_signed()
        );
        window.selected_index = 0;
        window.refresh_item_list(&mut ui);
        window.refresh_item_list(&mut ui);
        assert_eq!(window.card_choice, Some(CardChoice::Arch(30)));
        assert_eq!(card_requests(&mut ui), [(30, false)], "asked once");
        window.card_texts.insert(
            (30, false),
            InfoCardTexts {
                ids_name: 0x77,
                ..InfoCardTexts::default()
            },
        );
        window.refresh_item_list(&mut ui);
        assert_eq!(window.field_4e8, 30, "the gun's card shown");
        window.refresh_item_list(&mut ui);
        assert!(card_requests(&mut ui).is_empty(), "kept while shown");
        // Away and back: the card's texts are built afresh, as the
        // reference rebuilds them at each change of its archetype.
        window.selected_index = 1;
        window.refresh_item_list(&mut ui);
        window.selected_index = 0;
        window.refresh_item_list(&mut ui);
        assert_eq!(card_requests(&mut ui), [(30, false)], "asked again");
        assert!(!window.card_texts.contains_key(&(30, false)));
    }

    /// Next to a dealer, a commodity's card ends with its trade report in
    /// place of the stat table.
    #[test]
    fn a_dealer_shows_the_commodity_trade_report() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let button = ui
            .find_by_name(b"NNInventoryButton")
            .expect("the bar's inventory button");
        let _ = open_dealer(&mut ui, button, 1, 0, &InventoryInput::default());
        let dealer = ui.find_by_name(DEALER).expect("NN_Dealer");
        let line: Vec<u16> = "\n100 Base, System".encode_utf16().collect();
        let _ = with_window(&mut ui, Some(dealer), |d, ui, _| {
            d.show_info_card(
                ui,
                0x40,
                0,
                InfoCardTexts {
                    trade_report: Some(vec![line.clone()]),
                    ..InfoCardTexts::default()
                },
            );
        });
        let d = ui.widget::<NnInventory>(dealer).expect("the dealer");
        let card = ui
            .widget::<RichTextWin>(d.info_card_info.expect("the card"))
            .expect("a rich text window");
        let text: Vec<u16> = card
            .content
            .nodes
            .iter()
            .filter_map(|n| match n {
                RdlNode::Text(t) => Some(t.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        let tail: Vec<u16> = "100 Base, System".encode_utf16().collect();
        assert!(text.ends_with(&tail), "{}", String::from_utf16_lossy(&text));
    }

    fn equip_changes(ui: &mut Ui) -> Vec<EquipChange> {
        let mut out = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                && let crate::client::ClientRequest::EquipChange(c) = *r
            {
                out.push(c);
            }
        });
        out
    }

    /// `RefreshItemList`: next to an equipment dealer the first new list
    /// since the player's collision groups changed gives the Gf ship the
    /// window's list and a model built again; the next one does not, nor
    /// does one next to a commodity dealer.
    #[test]
    fn a_reloaded_hull_next_to_the_equipment_dealer_is_the_gf_ships_too() {
        let (_, armed) = armed_window(12.0);
        let rebuilt = |trade_mode: i32| {
            let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
            crate::neuronet::register(&mut ui.factory);
            let mut bar = None;
            super::super::main_button::system_init(&mut ui, &mut bar, true, true);
            let button = ui
                .find_by_name(b"NNInventoryButton")
                .expect("the bar's inventory button");
            let mut input = armed.input.clone();
            let list = std::mem::take(&mut input.loadout);
            let _ = open_dealer(&mut ui, button, trade_mode, 0, &input).expect("NN_Inventory");
            let _ = equip_changes(&mut ui);
            [2, 1].map(|n| {
                input.loadout = list[..n].to_vec();
                refresh_input(&mut ui, &input);
                let mut orders: Vec<_> = equip_changes(&mut ui)
                    .into_iter()
                    .map(|c| c.gf_ship)
                    .collect();
                orders.iter_mut().for_each(|o| o.sort_unstable());
                orders
            })
        };
        assert_eq!(rebuilt(3), [vec![vec![1, 2]], vec![]]);
        assert_eq!(rebuilt(1), [Vec::<Vec<u16>>::new(), vec![]]);
    }

    /// The weapons filter lists the two hardpoint rows first (the empty
    /// one selects nothing), then the unmounted gun; the gun in the bay is
    /// usable with a free hardpoint.
    #[test]
    fn the_hardpoint_rows_come_first() {
        let (ui, mut window) = armed_window(12.0);
        window.mode = 0;
        window.selected_index = 0;
        assert_eq!(window.selected_loadout_item(&ui).map(|r| r.id), Some(1));
        window.selected_index = 1;
        assert_eq!(
            window.selected_loadout_item(&ui),
            None,
            "the empty hardpoint"
        );
        window.selected_index = 2;
        assert_eq!(window.selected_loadout_item(&ui).map(|r| r.id), Some(2));
        let bay = &window.input.loadout[1];
        assert!(window.view_has_hardpoint(&ui, &bay.view, true));
        let mut ui = ui;
        let mut counter = 0;
        window.fill_loadout_rows(&mut ui, &mut counter);
        assert_eq!(counter, 3, "two hardpoints and the gun in the bay");
    }

    /// The toggle moves a mounted gun into the bay when the hold has room
    /// (the ship's hold less the cargo of the window's list, the gun in
    /// the bay's 6 units; its hardpoint out of the weapon groups), else
    /// asks for the
    /// "insufficient_cargo_space" voice; a gun in the bay goes onto the
    /// free hardpoint with the "mounted" voice. Docked, the list is sent.
    #[test]
    fn the_equip_toggle_moves_weapons() {
        let (mut ui, mut window) = armed_window(12.0);
        window.input.market = Some(Rc::new(MarketView::default()));
        let mounted = window.input.loadout[0].clone();
        window.ship_loadout.reverse();
        window.toggle_equip(&mut ui, &mounted, 1);
        let [change] = &equip_changes(&mut ui)[..] else {
            panic!("one change");
        };
        assert_eq!(
            change.loadout,
            [ItemChange {
                id: 1,
                hardpoint: None,
                equipped: false
            }]
        );
        assert_eq!(change.order, [2, 1], "as the window has them (PT305)");
        assert_eq!(
            change.weapon_group,
            Some(GroupChange::Remove(b"HpWeapon01".to_vec()))
        );

        let (mut ui, mut window) = armed_window(7.0);
        window.toggle_equip(&mut ui, &mounted, 1);
        let [change] = &equip_changes(&mut ui)[..] else {
            panic!("one change");
        };
        assert!(change.loadout.is_empty());
        assert_eq!(
            change.voice,
            Some(neuron_core::id::create_id(b"insufficient_cargo_space"))
        );

        let (mut ui, mut window) = armed_window(12.0);
        window.input.market = Some(Rc::new(MarketView::default()));
        let bay = window.input.loadout[1].clone();
        window.toggle_equip(&mut ui, &bay, 0);
        let [change] = &equip_changes(&mut ui)[..] else {
            panic!("one change");
        };
        assert_eq!(
            change.loadout,
            [ItemChange {
                id: 2,
                hardpoint: Some(b"HpWeapon02".to_vec()),
                equipped: true
            }]
        );
        assert_eq!(change.voice, Some(neuron_core::id::create_id(b"mounted")));
    }

    /// A selected row shows its item on the ship model: a mounted gun
    /// selects its hp class with view flag 0x20 (no dealer), an empty
    /// hardpoint's row and `ClearSelection` clear it, and a gun the toggle
    /// mounts selects it again.
    #[test]
    fn the_selected_item_shows_on_the_ship_model() {
        let (mut ui, mut window) = armed_window(12.0);
        window.input.market = Some(Rc::new(MarketView::default()));
        window.mode = 0;
        let view = window.ship_view.expect("a ship view");
        let selection = |ui: &Ui| {
            let v = ui.widget::<ShipViewControl>(view).unwrap();
            (v.selection.hp_class, v.view_flags & 0x30, v.sel_instance)
        };
        window.select_row(&mut ui, view, 0);
        assert_eq!(selection(&ui), (4, 0x20, -1), "the mounted gun");
        window.select_row(&mut ui, view, 1);
        assert_eq!(selection(&ui), (0, 0, -1), "the empty hardpoint");
        window.select_row(&mut ui, view, 0);
        window.clear_selection(&mut ui, view);
        assert_eq!(selection(&ui), (0, 0, -1));
        let bay = window.input.loadout[1].clone();
        window.toggle_equip(&mut ui, &bay, 0);
        assert_eq!(selection(&ui), (4, 0x20, -1), "the gun mounted");
        // A commodity in the bay selects no hp class, the flag kept.
        let mut window2 = window;
        let commodity = cargo(9, 10, 3, 2);
        assert!(window2.show_item(&mut ui, Some(&commodity), true));
        assert_eq!(selection(&ui), (0, 0x20, -1));
        window2.ship_view = None;
        assert!(!window2.show_item(&mut ui, None, false));
    }

    /// `LoadShip` gives the ship view the model's hardpoints, the list's
    /// external items with an attachment model on theirs; the list and the
    /// search read them, and a changed list attaches again.
    #[test]
    fn the_ship_view_loads_the_players_ship_and_its_items() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let view = ui.alloc(Some(Box::new(ShipViewControl::default())));
        let mut window = NnInventory::new_inventory();
        window.ship_view = Some(view);
        window.ship_arch_id = 5;
        let mut gun = cargo(1, 30, 0, 0x11);
        gun.hardpoint = Some(b"HpWeapon01".to_vec());
        if let Some(g) = gun.view.arch_good.as_mut() {
            g.visual_attachment = true;
        }
        let mut bare = gun.clone();
        bare.id = 2;
        bare.hardpoint = Some(b"HpWeapon02".to_vec());
        if let Some(g) = bare.view.arch_good.as_mut() {
            g.visual_attachment = false;
        }
        window.input.loadout = vec![gun, bare, cargo(3, 10, 3, 2)];
        window.input.ship_model = Rc::new(super::super::ship_hardpoints::ShipModel {
            ship_arch_id: 5,
            legal: vec![(0x0f, vec![b"HpWeapon01".to_vec(), b"HpWeapon02".to_vec()])],
            names: vec![
                b"HpWeapon02".to_vec(),
                b"HpWeapon01".to_vec(),
                b"HpMount".to_vec(),
            ],
            ..Default::default()
        });
        window.load_ship(&mut ui);
        let _ = window.with_ship_view(&mut ui, ShipHardpoints::build_list);
        let hardpoints = |ui: &Ui| {
            ui.widget::<ShipViewControl>(view)
                .unwrap()
                .hardpoints
                .clone()
        };
        let loaded = hardpoints(&ui);
        let names: Vec<&[u8]> = loaded.list().iter().map(|e| e.name.as_slice()).collect();
        assert_eq!(names, [&b"HpWeapon01"[..], b"HpWeapon02"]);
        let attached: Vec<bool> = loaded.summary().iter().map(|s| s.1).collect();
        assert_eq!(
            attached,
            [false, true, false],
            "the bare item attaches nothing"
        );

        window.input.loadout.remove(0);
        window.load_equipment(&mut ui);
        assert!(hardpoints(&ui).summary().iter().all(|s| !s.1));

        window.ship_arch_id = 6;
        window.load_ship(&mut ui);
        assert!(hardpoints(&ui).summary().is_empty(), "another ship's model");
    }

    /// With a ship the player's list sorts as `SortFrom` does (here by
    /// class, then archetype) and its rows count under their filter; a
    /// launcher whose projectile the list does not carry adds an
    /// ammunition row once. Without a ship nothing lists.
    /// The window keeps its own list (`FInventoryShipModel::Loadout`):
    /// `LoadShip` sorts the player's list into it, and it holds that list
    /// until the next `LoadShip` or `SortFrom`; without a ship `LoadShip`
    /// leaves it as it was.
    #[test]
    fn the_window_keeps_the_list_its_load_sorted() {
        let mut window = NnInventory::new_inventory();
        window.ship_view = None;
        window.input.loadout = vec![cargo(1, 30, 3, 7), cargo(3, 10, 3, 2)];
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        window.ship_arch_id = 5;
        window.load_ship(&mut ui);
        let ids = |w: &NnInventory| w.ship_loadout.iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(&window), [3, 1]);
        window.input.loadout = vec![cargo(2, 20, 3, 7)];
        assert_eq!(
            ids(&window),
            [3, 1],
            "the player's list is not the window's"
        );
        let source = window.input.loadout.clone();
        window.sort_from(&ui, &source);
        assert_eq!(ids(&window), [2]);
        window.ship_arch_id = 0;
        window.input.loadout = Vec::new();
        window.load_ship(&mut ui);
        assert_eq!(ids(&window), [2], "no ship: the list is not cleared");
    }

    #[test]
    fn the_players_list_fills_the_rows_with_a_ship() {
        let mut window = NnInventory::new_inventory();
        window.ship_view = None;
        window.input.ship_arch_id = 5;
        window.input.loadout = vec![cargo(1, 30, 3, 7), cargo(2, 20, 3, 7), cargo(3, 10, 3, 2)];
        let ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let order: Vec<u16> = window
            .sorted_loadout(&ui, &window.input.loadout)
            .iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(order, [3, 2, 1], "by class, then archetype");

        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        // `BindControls`: the player's ship and list into the window.
        window.ship_arch_id = 5;
        window.load_ship(&mut ui);
        window.mode = 3;
        let mut counter = 0;
        window.fill_loadout_rows(&mut ui, &mut counter);
        assert_eq!(counter, 3, "the cargo bay's rows");
        window.mode = 4;
        let mut counter = 0;
        window.fill_loadout_rows(&mut ui, &mut counter);
        assert_eq!(counter, 0, "no commodity");

        let mut gun = cargo(4, 40, 0, 1);
        gun.ammo = Some(41);
        window.input.loadout.push(gun);
        // `RefreshItemList`'s resync after the list changed.
        let source = window.input.loadout.clone();
        window.sort_from(&ui, &source);
        window.input.ammo_views.insert(
            41,
            StockedGood {
                arch_id: 41,
                filter_mode: 1,
                arch_good: Some(super::super::market::ArchGoodView {
                    id: 1041,
                    ..Default::default()
                }),
                ..StockedGood::default()
            },
        );
        window.mode = 1;
        let mut counter = 0;
        window.fill_loadout_rows(&mut ui, &mut counter);
        assert_eq!(counter, 1, "the missing ammunition's row");
        // Carried in the window's list (`find_matching_cargo`): no row.
        let mut rounds = cargo(5, 41, 1, 0x1f);
        rounds.count = 10;
        window.input.loadout.push(rounds);
        let source = window.input.loadout.clone();
        window.sort_from(&ui, &source);
        let mut counter = 0;
        window.fill_loadout_rows(&mut ui, &mut counter);
        assert_eq!(counter, 1, "carried: the rounds' own row, no missing row");

        window.ship_arch_id = 0;
        window.mode = 3;
        let mut counter = 0;
        window.fill_loadout_rows(&mut ui, &mut counter);
        assert_eq!(counter, 0, "no ship, no list");
    }

    /// A sale raises the stock, pays the player, asks the server to buy it
    /// and removes the item's count; a good off the market asks nothing.
    #[test]
    fn a_sale_raises_the_stock_and_asks_the_server() {
        use game_sim::protocol::ClientMessage;
        let mut market = client_market::ClientMarket::new();
        market.insert(
            9,
            client_market::ClientMarketGood {
                info: game_sim::data::base::MarketGood {
                    good_id: 9,
                    price: 20.0,
                    min_inventory: 0,
                    max_inventory: 0,
                    transaction: game_sim::data::base::TransactionType::BUY_AND_SELL,
                    min_level: 0.0,
                    min_rep: -1.0,
                },
                stock: 3,
                price_scale: 1.0,
            },
        );
        let sell = DealerSell {
            good_id: 9,
            item_id: 4,
            count: 2,
            cash: 40,
        };
        let messages = sell_messages(&mut market, 7, &sell);
        assert_eq!(market[&9].stock, 5);
        assert_eq!(messages.len(), 3);
        let ClientMessage::ReqChangeCash(cash) = &messages[0] else {
            panic!("the payment");
        };
        assert_eq!(cash.value, 40);
        assert_eq!(messages[1], client_market::sell_request(7, 9, 2));
        let ClientMessage::ReqRemoveItem(removed) = &messages[2] else {
            panic!("the item's removal");
        };
        assert_eq!((removed.equip_id, removed.count), (4, 2));
        let off = DealerSell { good_id: 8, ..sell };
        assert!(sell_messages(&mut market, 7, &off).is_empty());
    }

    /// The trade-route button: under the commodity filter with a selected
    /// item it asks the client for the commodity's trade routes; under
    /// another filter, or with nothing selected, nothing.
    #[test]
    fn the_trade_route_button_opens_the_commoditys_routes() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let mut window = NnInventory::new_inventory();
        window.input.ship_arch_id = 5;
        window.input.loadout = vec![cargo(1, 30, 4, 7)];
        window.ship_arch_id = 5;
        window.load_ship(&mut ui);
        let button = ui.alloc(None);
        window.trade_route_button = Some(button);
        let id = ui.alloc(None);
        let mut asked = Vec::new();
        for (mode, selected) in [(3, 0), (4, -1), (4, 0)] {
            window.mode = mode;
            window.selected_index = selected;
            let answer = window.property(
                &mut ui,
                id,
                Property::FromChild {
                    msg: 0x26,
                    from: button,
                    value: 0,
                },
            );
            assert_eq!(answer, 1);
            ui.drain_requests(&mut |_, r| {
                if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                    && let crate::client::ClientRequest::OpenCommodityByBase(arch) = *r
                {
                    asked.push((mode, selected, arch));
                }
            });
        }
        assert_eq!(asked, [(4, 0, 30)]);
    }

    /// Out of a base the own window jettisons its selected item: the button
    /// needs a lootable, unmounted, non-mission item and no pause; several
    /// ask for the quantity (the edit clamped to the count), and the accept
    /// asks the client for the jettison and starts the pause.
    #[test]
    fn the_selected_cargo_is_jettisoned_in_the_chosen_quantity() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let mut window = NnInventory::new_inventory();
        let mut lootable = cargo(1, 30, 3, 7);
        lootable.view.equipment.as_mut().unwrap().lootable = true;
        lootable.count = 5;
        window.input.ship_arch_id = 5;
        window.input.loadout = vec![lootable];
        window.mode = 3;
        window.selected_index = 0;
        window.ship_arch_id = 5;
        window.load_ship(&mut ui);
        let controls: [Option<NodeId>; 8] = std::array::from_fn(|_| Some(ui.alloc(None)));
        window.quantity_controls = controls;
        let id = ui.alloc(None);
        assert!(window.jettison_enabled(&ui));

        // Five of them: the quantity is asked for, starting at 1.
        window.jettison_selected(&mut ui);
        assert_eq!((window.field_93c, window.field_940), (1, 5));
        let mut asked = Vec::new();
        let mut drain = |ui: &mut Ui| {
            ui.drain_requests(&mut |_, r| {
                if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                    && let crate::client::ClientRequest::Jettison { item_id, count } = *r
                {
                    asked.push((item_id, count));
                }
            });
        };
        drain(&mut ui);
        // The edit's number is clamped to the count.
        let seven: Vec<u16> = "7".encode_utf16().collect();
        window.property(
            &mut ui,
            id,
            Property::EditText {
                from: controls[3].unwrap(),
                text: Some(seven),
                enter: false,
            },
        );
        assert_eq!(window.field_93c, 5);
        let two: Vec<u16> = "2".encode_utf16().collect();
        window.property(
            &mut ui,
            id,
            Property::EditText {
                from: controls[3].unwrap(),
                text: Some(two),
                enter: false,
            },
        );
        assert_eq!(window.field_93c, 2);
        // The accept: two of the item asked of the client, the pause on.
        window.property(
            &mut ui,
            id,
            Property::FromChild {
                msg: 0x26,
                from: controls[6].unwrap(),
                value: 0,
            },
        );
        drain(&mut ui);
        assert_eq!(asked, [(1, 2)]);
        assert_eq!(window.field_914, 1.0);
        assert!(!window.jettison_enabled(&ui), "paused");

        // Mounted, mission or not lootable: no jettison.
        window.field_914 = 0.0;
        for change in [
            |r: &mut LoadoutRow| r.equipped = true,
            |r: &mut LoadoutRow| r.mission = true,
            |r: &mut LoadoutRow| r.view.equipment.as_mut().unwrap().lootable = false,
        ] {
            let mut row = window.input.loadout[0].clone();
            row.equipped = false;
            change(&mut row);
            window.input.loadout = vec![row];
            window.load_ship(&mut ui);
            assert!(!window.jettison_enabled(&ui));
        }
    }

    /// The inventory's selected row is the filter's item at that position;
    /// selling it asks the client for the sale, the count capped by the
    /// item's and the cash at the market's price.
    #[test]
    fn the_selected_item_sells_at_the_market_price() {
        let mut market = client_market::ClientMarket::new();
        market.insert(
            1020,
            client_market::ClientMarketGood {
                info: game_sim::data::base::MarketGood {
                    good_id: 1020,
                    price: 15.0,
                    min_inventory: 0,
                    max_inventory: 0,
                    transaction: game_sim::data::base::TransactionType::BUY_AND_SELL,
                    min_level: 0.0,
                    min_rep: -1.0,
                },
                stock: 0,
                price_scale: 1.0,
            },
        );
        let mut window = NnInventory::new_inventory();
        window.input.ship_arch_id = 5;
        window.input.market = Some(Rc::new(super::super::market::MarketView {
            market,
            stocked: Vec::new(),
        }));
        window.input.loadout = vec![cargo(1, 30, 3, 7), cargo(2, 20, 3, 7)];
        window.mode = 3;
        window.selected_index = 0;
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        window.ship_arch_id = 5;
        window.load_ship(&mut ui);
        assert_eq!(window.selected_loadout_item(&ui).map(|r| r.id), Some(2));
        window.sell_selected(&mut ui, 10);
        let mut sold = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                && let crate::client::ClientRequest::DealerSell(sell) = *r
            {
                sold.push(sell);
            }
        });
        assert_eq!(
            sold,
            [DealerSell {
                good_id: 1020,
                item_id: 2,
                count: 3,
                cash: 45,
            }]
        );
        assert!(window.field_3b8 && !window.result_4e5);
    }
    /// A ship dealer (its view and list, on hull 9) beside the player's
    /// window showing the new hull, with a hold of `hold` units.
    fn ship_dealer(hold: f32) -> (Ui, NodeId, NodeId) {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let partner_view = ui.alloc(Some(Box::new(ShipViewControl::default())));
        let dealer_view = ui.alloc(Some(Box::new(ShipViewControl::default())));
        let mut partner = NnInventory::new_inventory();
        partner.ship_view = Some(partner_view);
        partner.input.ship_arch_id = 7;
        partner.input.market = Some(Rc::new(priced(&[(1030, 500.0), (1031, 10.0)])));
        let partner_id = ui.alloc(Some(Box::new(partner)));
        let mut dealer = NnInventory::new_dealer();
        dealer.trade_mode = 2;
        dealer.inventory = Some(partner_id);
        dealer.ship_view = Some(dealer_view);
        dealer.input.market = Some(Rc::new(priced(&[(1030, 500.0), (1031, 10.0)])));
        let sell = ui.alloc(None);
        dealer.dealer_controls.buy_sell_trade_button = Some(sell);
        let dealer_id = ui.alloc(Some(Box::new(dealer)));
        let model = Rc::new(super::super::ship_hardpoints::ShipModel {
            ship_arch_id: 9,
            legal: vec![(0x0f, vec![b"HpWeapon01".to_vec()])],
            names: vec![b"HpWeapon01".to_vec()],
            ..Default::default()
        });
        for id in [partner_id, dealer_id] {
            let _ = with_window(&mut ui, Some(id), |w, ui, _| {
                w.ship_arch_id = 9;
                w.load_ship_from(ui, &[], &model, false);
            });
        }
        if let Some(p) = ui.widget_mut::<NnInventory>(partner_id) {
            p.dealer = Some(dealer_id);
        }
        if let Some(d) = ui.widget_mut::<NnInventory>(dealer_id) {
            d.package = Some(PackageHull {
                model,
                hold_size: hold,
                nanobot_limit: 5,
                battery_limit: 3,
            });
        }
        (ui, partner_id, dealer_id)
    }

    /// The gun and the ore the ship dealer's tests move.
    fn gun_and_ore() -> (LoadoutRow, LoadoutRow) {
        let mut gun = cargo(1, 30, 0, 0x11);
        gun.count = 1;
        gun.view.mount.hp_class = 0x0f;
        let mut ore = cargo(2, 31, 4, 0);
        ore.count = 6;
        for row in [&mut gun, &mut ore] {
            row.view.equipment.as_mut().unwrap().volume = 1.0;
        }
        (gun, ore)
    }

    fn click_transfer(ui: &mut Ui, dealer: NodeId, selected: i32, count: i32) {
        let _ = with_window(ui, Some(dealer), |d, ui, id| {
            d.selected_index = selected;
            d.field_988 = count;
            let button = d.dealer_controls.buy_sell_trade_button.unwrap();
            assert_eq!(d.click(ui, id, button), 1);
            assert_eq!(d.field_988, 1, "the quantity back at 1");
        });
    }

    fn list(ui: &Ui, window: NodeId) -> Vec<(u16, i32, Option<Vec<u8>>, RowOwner)> {
        let rows = &ui.widget::<NnInventory>(window).unwrap().ship_loadout;
        rows.iter()
            .map(|r| (r.id, r.count, r.hardpoint.clone(), r.owner))
            .collect()
    }

    /// The ship dealer's transfer button (PT196): a gun of the player's
    /// left on the dealer goes onto the new hull's free hardpoint, a part
    /// of a stack into its hold; with the item selected on the player's
    /// side it comes back. An item that has no room stays, with the
    /// "insufficient_cargo_space" voice.
    #[test]
    fn the_transfer_button_moves_items_between_the_ships() {
        let (mut ui, partner, dealer) = ship_dealer(4.0);
        let (gun, ore) = gun_and_ore();
        if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
            d.ship_loadout = [gun, ore]
                .map(|r| LoadoutRow {
                    owner: RowOwner::Dealer,
                    ..r
                })
                .to_vec();
        }
        let hp = Some(b"HpWeapon01".to_vec());
        click_transfer(&mut ui, dealer, 0, 1);
        assert_eq!(list(&ui, partner), [(1, 1, hp.clone(), RowOwner::Dealer)]);
        click_transfer(&mut ui, dealer, 0, 4);
        assert_eq!(
            list(&ui, partner),
            [
                (1, 1, hp.clone(), RowOwner::Dealer),
                (2, 4, None, RowOwner::Dealer)
            ]
        );
        assert_eq!(list(&ui, dealer), [(2, 2, None, RowOwner::Dealer)]);
        // The hold is full.
        ui.drain_requests(&mut |_, _| {});
        click_transfer(&mut ui, dealer, 0, 1);
        assert_eq!(list(&ui, dealer).len(), 1);
        let mut voices = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                && let crate::client::ClientRequest::NnVoice(id) = *r
            {
                voices.push(id);
            }
        });
        assert_eq!(
            voices,
            [neuron_core::id::create_id(b"insufficient_cargo_space")]
        );
        // Back again: three of the ore, joined with what was left.
        if let Some(p) = ui.widget_mut::<NnInventory>(partner) {
            p.mode = 4;
            p.selected_index = 0;
        }
        click_transfer(&mut ui, dealer, -1, 3);
        assert_eq!(list(&ui, partner)[1], (2, 1, None, RowOwner::Dealer));
        assert_eq!(list(&ui, dealer).len(), 2);
        assert_eq!(
            ui.widget::<NnInventory>(partner).unwrap().selected_index,
            -1
        );
    }

    /// The player's own equipment on the new ship costs nothing, what stays
    /// with the dealer is paid, and a package's item given back lowers the
    /// price (PT196).
    #[test]
    fn the_ships_price_leaves_out_the_players_own_equipment() {
        let (mut ui, partner, dealer) = ship_dealer(100.0);
        let (gun, ore) = gun_and_ore();
        let model = {
            let d = ui.widget::<NnInventory>(dealer).unwrap();
            Rc::clone(&d.package.as_ref().unwrap().model)
        };
        // The player's gun and ore saved at the open; the package's own gun.
        let _ = with_window(&mut ui, Some(partner), |p, ui, _| {
            p.saved_ids = vec![1, 2];
            let package = LoadoutRow {
                id: 0,
                ..gun.clone()
            };
            p.load_ship_from(ui, &[package], &model, false);
        });
        let _ = with_window(&mut ui, Some(dealer), |d, ui, _| {
            d.load_ship_from(ui, &[gun.clone(), ore.clone()], &model, false);
            d.field_9f8 = 10_000;
            d.input.credits = 100_000;
        });
        let cost = |ui: &mut Ui| {
            ui.drain_requests(&mut |_, _| {});
            let saved = [partner, dealer]
                .map(|w| ui.widget::<NnInventory>(w).unwrap().ship_loadout.clone());
            let _ = with_window(ui, Some(dealer), |d, ui, _| d.buy_ship(ui));
            let mut cost = None;
            ui.drain_requests(&mut |_, r| {
                if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                    && let crate::client::ClientRequest::BuyShip(p) = *r
                {
                    cost = Some(p.cost);
                }
            });
            for (w, rows) in [partner, dealer].into_iter().zip(saved) {
                ui.widget_mut::<NnInventory>(w).unwrap().ship_loadout = rows;
            }
            cost.expect("the purchase")
        };
        // The hull and its gun (500), less the own gun at the used-goods
        // rate (150) and six ore at 10.
        assert_eq!(cost(&mut ui), 10_000 + 500 - 150 - 60);
        // The ore onto the new ship: neither sold nor bought.
        let _ = with_window(&mut ui, Some(dealer), |d, _, _| d.mode = 4);
        let at = list(&ui, dealer).iter().position(|r| r.0 == 2).unwrap();
        click_transfer(&mut ui, dealer, i32::try_from(at).unwrap(), 6);
        assert_eq!(cost(&mut ui), 10_000 + 500 - 150);
        // The package's gun given back.
        if let Some(p) = ui.widget_mut::<NnInventory>(partner) {
            p.mode = 0;
            p.selected_index = 0;
        }
        click_transfer(&mut ui, dealer, -1, 1);
        assert_eq!(cost(&mut ui), 10_000 - 150);
    }

    /// What the ship dealer hands over: no more than the new hold takes
    /// (reason 4 for nothing), nor more nanobots and shield batteries than
    /// the new ship's limits (reasons 9 and 10).
    #[test]
    fn the_new_ship_limits_what_it_takes() {
        let (mut ui, partner, dealer) = ship_dealer(4.0);
        let (_, mut ore) = gun_and_ore();
        let limit = |ui: &mut Ui, row: &LoadoutRow| {
            with_window(ui, Some(dealer), |d, ui, _| {
                d.ship_loadout = vec![row.clone()];
                d.selected_index = 0;
                d.transfer_limit(ui, row.count)
            })
            .unwrap()
        };
        assert_eq!(limit(&mut ui, &ore), (4, 0));
        ore.view.equipment.as_mut().unwrap().volume = 5.0;
        assert_eq!(limit(&mut ui, &ore), (0, 4));
        for (name, most, why) in [
            (&b"ge_s_repair_01"[..], 5, 9),
            (&b"ge_s_battery_01"[..], 3, 10),
        ] {
            let mut bots = cargo(3, neuron_core::id::create_id(name), 3, 0);
            bots.count = 50;
            if let Some(p) = ui.widget_mut::<NnInventory>(partner) {
                p.ship_loadout.clear();
            }
            assert_eq!(limit(&mut ui, &bots), (most, 0));
            bots.count = most;
            if let Some(p) = ui.widget_mut::<NnInventory>(partner) {
                p.ship_loadout = vec![bots.clone()];
            }
            assert_eq!(limit(&mut ui, &bots), (0, why));
        }
    }

    /// Next to the ship dealer the toggle changes the window's own list and
    /// nothing is sent, and the moved item's row stays selected (PT195,
    /// PT196).
    #[test]
    fn the_equip_toggle_keeps_its_item_selected() {
        let (mut ui, mut window) = armed_window(12.0);
        let mut dealer = NnInventory::new_dealer();
        dealer.trade_mode = 2;
        window.dealer = Some(ui.alloc(Some(Box::new(dealer))));
        window.input.market = Some(Rc::new(MarketView::default()));
        window.mode = 0;
        window.refresh_item_list(&mut ui);
        assert_eq!(window.row_count, 3, "two hardpoints and the gun in the bay");
        window.selected_index = 2;
        let bay = window.selected_loadout_item(&ui).expect("the bay's gun");
        window.toggle_equip(&mut ui, &bay, 0);
        let [change] = &equip_changes(&mut ui)[..] else {
            panic!("one change");
        };
        assert!(change.loadout.is_empty(), "nothing for the server");
        window.refresh_item_list(&mut ui);
        assert_eq!((window.row_count, window.selected_index), (2, 1));
        assert_eq!(window.selected_loadout_item(&ui).map(|r| r.id), Some(2));
        assert_eq!(window.focus_item, None, "spent");
    }

    /// Without a dealer the filter chosen last is kept for the next
    /// inventory; a change of filter or row hides the jettison's quantity
    /// panel (PT195).
    #[test]
    fn the_last_filter_is_kept_and_hides_the_quantity_panel() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let mut window = NnInventory::new_inventory();
        window.quantity_controls = std::array::from_fn(|_| Some(ui.alloc(None)));
        let id = ui.alloc(None);
        let shown = |ui: &Ui, w: &NnInventory| {
            ui.node(w.quantity_controls[0].unwrap()).unwrap().flags & VISIBLE != 0
        };
        let kept = |ui: &mut Ui| {
            let mut modes = Vec::new();
            ui.drain_requests(&mut |_, r| {
                if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                    && let crate::client::ClientRequest::InventoryLastMode(mode) = *r
                {
                    modes.push(mode);
                }
            });
            modes
        };
        window.show_quantity_controls(&mut ui, true);
        window.set_mode(&mut ui, id, 4, true);
        assert!(!shown(&ui, &window));
        window.show_quantity_controls(&mut ui, true);
        window.select_row(&mut ui, id, 0);
        assert!(!shown(&ui, &window));
        assert_eq!(kept(&mut ui), [4]);
        window.dealer = Some(ui.alloc(Some(Box::new(NnInventory::new_dealer()))));
        window.set_mode(&mut ui, id, 0, true);
        assert!(kept(&mut ui).is_empty(), "a dealer's filter is not kept");
    }

    /// "View Ship Infocard": nothing selected, and the card shows the ship.
    /// A card shown on the dealer makes its partner show its own again
    /// (PT195).
    #[test]
    fn the_ships_infocard_button_shows_the_ship() {
        let (mut ui, partner, dealer) = ship_dealer(4.0);
        let info = ui.alloc(None);
        let _ = with_window(&mut ui, Some(partner), |p, ui, id| {
            p.ship_info_button = Some(info);
            p.selected_index = 3;
            p.field_4e8 = 30;
            p.click(ui, id, info);
            assert_eq!((p.selected_index, p.field_4e0), (-1, true));
        });
        let _ = with_window(&mut ui, Some(dealer), |d, ui, _| {
            d.show_info_card(ui, 31, 0, InfoCardTexts::default());
        });
        assert_eq!(ui.widget::<NnInventory>(partner).unwrap().field_4e8, 0);
    }

    /// An engine and a mission's cargo stay with the player (PT197): the
    /// line that says so stands in place of the price, the quantity and the
    /// button, which a click then can't reach; an ordinary item shows them.
    /// The ship dealer refuses the engine on both sides and lets a mission's
    /// cargo move to the new ship.
    #[test]
    fn an_engine_and_a_missions_cargo_are_not_sold() {
        let (mut ui, partner, dealer) = ship_dealer(100.0);
        let (_, ore) = gun_and_ore();
        let mut engine = ore.clone();
        engine.view.arch_id = 40;
        engine.view.equipment.as_mut().unwrap().class_type = ENGINE_CLASS;
        let mission = LoadoutRow {
            mission: true,
            ..ore.clone()
        };
        let [error, price, edit] = [(); 3].map(|()| ui.alloc(None));
        if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
            d.dealer_controls.error_help = Some(error);
            d.dealer_controls.transfer_price_text = Some(price);
            d.dealer_controls.quantity_edit = Some(edit);
        }
        for w in [partner, dealer] {
            ui.node_mut(w).unwrap().flags |= ACTIVE | VISIBLE;
        }
        let button = {
            let d = ui.widget::<NnInventory>(dealer).unwrap();
            d.dealer_controls.buy_sell_trade_button.unwrap()
        };
        let mut offered = |trade: i32, own: bool, item: &LoadoutRow| {
            let selected = |on: bool| if on { 0 } else { -1 };
            if let Some(p) = ui.widget_mut::<NnInventory>(partner) {
                p.mode = 4;
                p.selected_index = selected(!own);
                p.ship_loadout = vec![item.clone()];
            }
            let _ = with_window(&mut ui, Some(dealer), |d, ui, id| {
                d.trade_mode = trade;
                d.mode = 4;
                d.selected_index = selected(own);
                d.row_count = 1;
                d.ship_loadout = if trade == 2 {
                    vec![item.clone()]
                } else {
                    Vec::new()
                };
                // As the selected row's fill leaves it.
                d.transfer_arch = item.view.arch_id;
                d.transfer_count = item.count;
                d.dealer_update(ui, id);
            });
            let shown = |id: NodeId| ui.node(id).unwrap().flags & VISIBLE != 0;
            let controls = [button, price, edit].map(shown);
            assert_eq!(controls, [!shown(error); 3], "one or the other");
            controls[0]
        };
        // The goods and the equipment dealer.
        for trade in [1, 3] {
            assert!(!offered(trade, false, &engine));
            assert!(!offered(trade, false, &mission));
            assert!(offered(trade, false, &ore));
        }
        // The ship dealer, from the new ship and onto it.
        for own in [false, true] {
            assert!(!offered(2, own, &engine));
            assert!(offered(2, own, &mission));
            assert!(offered(2, own, &ore));
        }
    }

    /// Selling (PT197): the player's selected stack is offered whole, a
    /// mission's item is refused (0x575), and a mounted weapon leaves the
    /// weapon groups as it is sold.
    #[test]
    fn a_sale_offers_the_stack_and_refuses_a_missions_item() {
        let (mut ui, partner, dealer) = ship_dealer(4.0);
        crate::neuronet::register(&mut ui.factory);
        let (gun, ore) = gun_and_ore();
        let error = ui.alloc(None);
        let edit = ui.alloc(None);
        if let Some(d) = ui.widget_mut::<NnInventory>(dealer) {
            d.trade_mode = 1;
            d.dealer_controls.error_help = Some(error);
            d.dealer_controls.quantity_edit = Some(edit);
        }
        for w in [partner, dealer] {
            ui.node_mut(w).unwrap().flags |= ACTIVE | VISIBLE;
        }
        for mission in [false, true] {
            if let Some(p) = ui.widget_mut::<NnInventory>(partner) {
                p.mode = 4;
                p.selected_index = 0;
                p.ship_loadout = vec![LoadoutRow {
                    mission,
                    ..ore.clone()
                }];
            }
            let _ = with_window(&mut ui, Some(dealer), |d, ui, id| {
                d.field_9f4 = true;
                d.dealer_update(ui, id);
                assert_eq!(d.field_988, 6, "the whole stack");
            });
            let refused = ui.node(error).unwrap().flags & VISIBLE != 0;
            assert_eq!(refused, mission);
        }
        if let Some(p) = ui.widget_mut::<NnInventory>(partner) {
            p.mode = 0;
            p.selected_index = 0;
            p.ship_loadout = vec![LoadoutRow {
                hardpoint: Some(b"HpWeapon01".to_vec()),
                equipped: true,
                ..gun
            }];
        }
        let _ = with_window(&mut ui, Some(partner), |p, ui, _| {
            let _ = p.with_ship_view(ui, ShipHardpoints::build_list);
        });
        ui.drain_requests(&mut |_, _| {});
        let _ = with_window(&mut ui, Some(partner), |p, ui, _| p.sell_selected(ui, 1));
        let [change] = &equip_changes(&mut ui)[..] else {
            panic!("the weapon groups' change");
        };
        assert_eq!(
            change.weapon_group,
            Some(GroupChange::Remove(b"HpWeapon01".to_vec()))
        );
    }
}
