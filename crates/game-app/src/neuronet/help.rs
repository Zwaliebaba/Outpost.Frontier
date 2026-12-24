//! The NeuroNet's information window (`nn_help.cpp`, the factory class
//! "NN_Help"): the panel the bar's info button (`USER_HELP`, panel 0x6a)
//! opens, with what the player knows of the ship's target, the base the
//! player is docked at or the place in space, in a rich-text window.
//!
//! The port so far: the construction and, docked without a target, the
//! base's card (`Create`: the base's and the system's names in ids 0x55c's
//! format, two line breaks, the base's infocard, then the infocard map's
//! sections the player's visit flags allow: the base's goods, which the
//! client draws the market for ([`base_goods`], [`set_goods`]), and the
//! extra infocard), in space without a target the place (the system's
//! name, ids 0x561 and the sector, then the zone the player is in with its
//! infocard), over what its owner gives it ([`HelpInput`]), slot 23's
//! close (0xEF02) and `SetProperty`'s close button
//! (`NnMainButtonOnModalOpen`). In space with the ship's target the window
//! shows the target (`ShowObjectInfo` over the [`ObjectInfo`] the HUD
//! target panel's view carries), at `Create` and when the panel's view
//! changes ([`show_object`]). A base whose system objects give no infocard
//! shows a mission-created base's ([`load_mission_created_solars`]).

use std::collections::BTreeMap;
use std::rc::Rc;

use game_sim::data::universe::SystemObject;
use neuron_client::text::rdl::{RdlNode, RenderDisplayList, append_text_maybe_markup, load_ids};
use neuron_client::ui::children::{
    ButtonInit, TextInit, create_button_control, create_rich_text_win, create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::ini::IniReader;
use neuron_core::math::Vector;
use neuron_core::num::trunc_to_i32;

use super::arrival_text::{char_upper, format_strings, ids_text};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Help";
const CLASS_NAME: &str = "NN_Help";
/// The bar's panel id (`NN_MainButton::OnEvent`'s 0x6a).
pub const PANEL_ID: i32 = 0x6a;

const INFO_WINDOW_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";
/// The card's style.
pub(crate) const CARD_STYLE: u16 = 0x9ca4;
/// The docked card's first line: the base's and the system's names.
const IDS_BASE_FORMAT: u32 = 0x55c;
/// The space card's text between the system's name and the sector.
const IDS_SPACE_LINE: u32 = 0x561;
/// `G_NnTextScratchCapacity`, in characters.
const SCRATCH_CHARS: usize = 0x1000;
/// `kDoubleLineBreak` and `kEmptyParagraph`.
const DOUBLE_LINE_BREAK: &str = "\n\n";
pub(crate) const EMPTY_PARAGRAPH: &str = "<RDL><TEXT><PARA/></TEXT></RDL>";
/// The visit bits of the card's sections: the extra infocard, the
/// commodities, the equipment and the ships for sale.
pub(crate) const VISIT_EXTRA: u8 = 0x02;
const VISIT_COMMODITIES: u8 = 0x04;
const VISIT_EQUIPMENT: u8 = 0x08;
const VISIT_SHIPS: u8 = 0x10;

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// What the window reads of the client at its `Create`; given by its
/// owner when it makes it.
#[derive(Clone, Debug, Default)]
pub struct HelpInput {
    /// `IsPlayerDocked()`.
    pub docked: bool,
    /// `GetPlayerBaseIdbaseline()`: the base the goods sections list.
    pub base_id: u32,
    /// The `strid_name` of the player's system (`ISystem` slot 3), 0 for
    /// none.
    pub system_name_ids: i32,
    /// `GetClientCurrentBaseStridName`, 0 for none.
    pub base_name_ids: i32,
    /// The `ids_info` of the system object that is the player's base
    /// ([`base_info`]), 0 for none.
    pub base_ids_info: i32,
    /// That object's visit bits: its `visit` OR the player's visit-map
    /// flags of its nickname (`GetPlayerVisitFlags`; none, 0).
    pub visit_flags: u8,
    /// The infocard map's entry of `base_ids_info` (`InfocardMapFind`).
    pub infocard: Option<InfocardMapEntry>,
    /// In space, the player's ship's position (`GetPlayerObjRW()`'s
    /// `get_position`); `None` docked or without a ship.
    pub player_position: Option<Vector>,
    /// The player's system's `NavMapScale`, `None` without a system.
    pub nav_map_scale: Option<f32>,
    /// The zone the player is in (`NavMapZoneAt(system, pos, 1, 0, 0)`):
    /// its name's and its info's ids.
    pub zone: Option<(i32, i32)>,
    /// In space, the ship's target (`CShip::get_target`, kept by id for
    /// the text: `G_bNnHelpPendingTarget`): `Some(None)` when the client's
    /// objects no longer have it (`ClientObjDb_FindObject` fails), which
    /// leaves the card empty; `None` without a target.
    pub target: Option<Option<ObjectInfo>>,
    /// The infocard map (`InfocardMapFind` of a target's own infocard).
    pub infocard_map: Option<Rc<BTreeMap<u32, InfocardMapEntry>>>,
}

/// `HUD_Waypoint::GetWaypointEntry`'s answer as the card shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaypointLine {
    /// The player's own waypoint: its index (ids 0x465, then the index
    /// plus one).
    User(i32),
    /// A route's: its best-path record's marker as `FmtStrSprintf`
    /// formats it; `None` without the record.
    Route(Option<Vec<u16>>),
}

/// What `NnHelp::ShowObjectInfo` reads of an object, a `CSimple`; each
/// line's value is `None` (or 0) where the reference writes no line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectInfo {
    /// `CSimple::TypeBits` (+0xe0).
    pub type_bits: u32,
    /// `HudObjectVisitFlags`: a solar's visit byte OR the visit map's flags
    /// of its id; 1 for any other object.
    pub visit: u8,
    /// `GetObjectIdsName`.
    pub ids_name: u32,
    /// `GetShipPilotName`, `None` or empty without one.
    pub pilot: Option<Vec<u16>>,
    /// `GetAttitudeClass(player, object)` with the player's ship and type
    /// bits 0x7f0100.
    pub attitude: Option<i32>,
    /// With type bits 0x7f0000, `ftol(hit / max * 100)`.
    pub hull: Option<i32>,
    /// A `CEqObj`'s shield (`HudSampleShieldHitPoints`) as a percentage,
    /// when its capacity is above 0.
    pub shield: Option<i32>,
    /// A ship's `get_group_name`, 0 for none.
    pub group: u32,
    /// With a group, `Reputation::get_info_card` of the ship's
    /// affiliation (`Vibe::GetAffiliation`), 0 for none.
    pub affiliation_card: u32,
    /// With type bits 0x200, the HUD waypoint's entry, `None` when it is
    /// not live.
    pub waypoint: Option<WaypointLine>,
    /// A loot object's contents' infocard (its good's `ids_info`, else the
    /// contents archetype's), `None` without contents.
    pub loot_info: Option<u32>,
    /// A `CEqObj`'s `Vibe::GetInfocard`, 0 for none.
    pub vibe_infocard: u32,
    /// A `CEqObj`'s `DockingBaseId` (+0x160).
    pub docking_base: u32,
}

/// An entry of the infocard map (`FInfocardMapEntry`, `interface\
/// InfocardMap.ini`'s `map` lines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InfocardMapEntry {
    /// Value 1: the infocard appended after the info text.
    pub extra_ids: i32,
    /// Value 2: the equipment list (1 when empty).
    pub equipment: i32,
    /// Value 3: the commodity lists (1 when empty).
    pub commodities: i32,
    /// Value 4: the ships for sale (1 when empty).
    pub ships: i32,
}

/// `FInfocardMap::Load` over the file's text: every `map` line of the
/// `[InfocardMapTable]` sections by its key (`ftol` of value 0); the first
/// line of a key keeps it.
#[must_use]
pub fn load_infocard_map(text: &[u8]) -> BTreeMap<u32, InfocardMapEntry> {
    let mut map = BTreeMap::new();
    let mut reader = IniReader::new();
    if !reader.open_memory(text) {
        return map;
    }
    // `get_value_float` answers a float; `ftol` truncates it.
    let int = |reader: &mut IniReader, index: u32| {
        trunc_to_i32(f64::from(reader.value_float(index) as f32))
    };
    while reader.read_header() {
        if !reader.is_header(b"InfocardMapTable") {
            continue;
        }
        while reader.read_value() {
            if !reader.is_value(b"map") {
                continue;
            }
            let key = int(&mut reader, 0).cast_unsigned();
            let mut entry = InfocardMapEntry {
                extra_ids: int(&mut reader, 1),
                equipment: 1,
                commodities: 1,
                ships: 1,
            };
            if !reader.is_value_empty(2) {
                entry.equipment = int(&mut reader, 2);
            }
            if !reader.is_value_empty(3) {
                entry.commodities = int(&mut reader, 3);
            }
            if !reader.is_value_empty(4) {
                entry.ships = int(&mut reader, 4);
            }
            map.entry(key).or_insert(entry);
        }
    }
    map
}

/// A record of `Universe\MissionCreatedSolars.ini` (`FMissionCreatedSolar`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MissionCreatedSolar {
    /// `base`'s id (`CreateID`).
    pub base_id: u32,
    /// `pos`.
    pub pos: Vector,
    /// `ids_info` (`ftol` of the float).
    pub ids_info: i32,
}

/// `LoadMissionCreatedSolars` over the file's text: in each
/// `[MissionCreatedSolar]` section, a record each time `base`, `ids_info`
/// and `pos` have all been seen since the last one (the values themselves
/// carry over from earlier sections, the seen flags do not).
#[must_use]
pub fn load_mission_created_solars(text: &[u8]) -> Vec<MissionCreatedSolar> {
    let mut solars = Vec::new();
    let mut reader = IniReader::new();
    if !reader.open_memory(text) {
        return solars;
    }
    let (mut base_id, mut ids_info, mut pos) = (0, 0, Vector::ZERO);
    while reader.read_header() {
        if !reader.is_header(b"MissionCreatedSolar") {
            continue;
        }
        let (mut has_base, mut has_info, mut has_pos) = (false, false, false);
        while reader.read_value() {
            if reader.is_value(b"base") {
                base_id = neuron_core::id::create_id(&reader.value_string());
                has_base = true;
            } else if reader.is_value(b"ids_info") {
                ids_info = trunc_to_i32(f64::from(reader.value_float(0) as f32));
                has_info = true;
            } else if reader.is_value(b"pos") {
                let mut f = |i| reader.value_float(i) as f32;
                pos = v(f(0), f(1), f(2));
                has_pos = true;
            }
            if has_base && has_info && has_pos {
                solars.push(MissionCreatedSolar {
                    base_id,
                    pos,
                    ids_info,
                });
                (has_base, has_info, has_pos) = (false, false, false);
            }
        }
    }
    solars
}

/// `Create`'s two passes over the player's system's objects for the
/// player's base `base_id`: the first object whose `base` is it; when it
/// has no `ids_info` (or there is none), the first that docks with it
/// replaces it. The match gives the card's infocard and its visit bits;
/// without an infocard the panel sources take a mission-created base's
/// ([`load_mission_created_solars`]).
#[must_use]
pub fn base_object(objects: &[SystemObject], base_id: u32) -> Option<&SystemObject> {
    let first = objects.iter().find(|o| o.base == base_id);
    if first.is_some_and(|o| o.ids_info != 0) {
        return first;
    }
    objects.iter().find(|o| o.dock_with == base_id).or(first)
}

/// The `ids_info` of [`base_object`]'s match, 0 without one.
#[must_use]
pub fn base_info(objects: &[SystemObject], base_id: u32) -> i32 {
    base_object(objects, base_id).map_or(0, |o| o.ids_info)
}

/// The window (`NN_Help`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnHelp {
    pub control: WinControl,
    pub input: HelpInput,
    /// `+0x32c` "PlayerInfoCloseButton".
    pub close_button: Option<NodeId>,
    /// `+0x330` "PlayerInfoText".
    pub text: Option<NodeId>,
    /// `+0x334` "PlayerInfoTitle".
    pub title: Option<NodeId>,
    /// The base's goods sections, once the client has drawn the market
    /// ([`set_goods`]).
    pub goods: Option<Vec<GoodsSection>>,
    /// The object the card shows (`ShowObjectInfo`), `None` for the
    /// place's card.
    pub object: Option<ObjectInfo>,
}

/// A line of the goods sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoodsLine {
    /// A name (ids) and the item tail.
    Name(u32),
    /// A name (ids), then " " + the price grouped + the item tail
    /// (`AppendPricedItem`).
    Priced(u32, i32),
}

/// A section of `NnHelpAppendBaseGoods`: its title (ids) and its lines;
/// without any, the "none" line (ids 0x67b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoodsSection {
    pub title: u32,
    pub lines: Vec<GoodsLine>,
}

/// The goods sections a docked card asks for: the commodities, the
/// equipment and the ships for sale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GoodsWanted {
    pub commodities: bool,
    pub equipment: bool,
    pub ships: bool,
}

impl GoodsWanted {
    /// The sections a card of `visit` asks of its infocard map entry:
    /// each when its visit bit and the entry's value are set.
    #[must_use]
    pub fn of(entry: &InfocardMapEntry, visit: u8) -> GoodsWanted {
        GoodsWanted {
            commodities: visit & VISIT_COMMODITIES != 0 && entry.commodities != 0,
            equipment: visit & VISIT_EQUIPMENT != 0 && entry.equipment != 0,
            ships: visit & VISIT_SHIPS != 0 && entry.ships != 0,
        }
    }

    /// Any section.
    #[must_use]
    pub fn any(self) -> bool {
        self.commodities || self.equipment || self.ships
    }
}

/// The section titles and the "none" line.
const IDS_SHIPS: u32 = 0x669;
const IDS_COMMODITIES_SOLD: u32 = 0x668;
const IDS_COMMODITIES_BOUGHT: u32 = 0x667;
const IDS_EQUIPMENT: u32 = 0x66a;
const IDS_NONE: u32 = 0x67b;
/// `AppendSectionTitle`'s style before the title.
const TITLE_STYLE: u16 = 0xf64;
/// `kLineBreak`, `kTitleTail`, `kItemTail` and `kPriceLead`.
const LINE_BREAK: &str = "\n";
const TITLE_TAIL: &str = "\n    ";
const ITEM_TAIL: &str = "\n     ";
const PRICE_LEAD: &str = " ";
/// `HpAttachmentType` 3: munitions, which the equipment list leaves out.
const HP_MUNITION: u32 = 3;

/// `_wcsicmp`'s order: each character with A-Z folded to a-z.
fn wcsicmp(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    let fold = |c: u16| {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&c) {
            c + 32
        } else {
            c
        }
    };
    a.iter().map(|&c| fold(c)).cmp(b.iter().map(|&c| fold(c)))
}

/// `NnHelpAppendBaseGoods`'s sections over the base's market (filled for
/// the card, [`crate::neuronet::market::client_market`]), in its order:
/// the ships for sale (each package's hull's ship); the commodities in
/// stock that sell here at or below their good-buy price, by name; every
/// good with an archetype whose price here is at or above its good-sell
/// price; the equipment in stock but the munitions, by name. `name` is the
/// ids string of a name (`GetIdsStringWWithRawFallback`, 0x40 wide), which
/// the sort compares (`NnHelpSortGoodsByName`: a bubble sort by
/// `_wcsicmp`, which a stable sort repeats). A ship package whose hull or
/// ship is missing is left out (the reference reads it without a test).
#[must_use]
pub fn base_goods(
    data: &game_sim::data::config::GameData,
    market: &crate::base::market::ClientMarket,
    wanted: GoodsWanted,
    name: &dyn Fn(u32) -> Vec<u16>,
) -> Vec<GoodsSection> {
    use crate::base::market::{collect_category, price};
    use game_sim::data::goods::GoodCategory;
    let goods = &data.goods;
    let equipment = &data.archetypes.equipment;
    let equipment_name = |good: u32| {
        equipment
            .get(&goods.good_to_arch(good))
            .map(|e| e.root.ids_name.cast_unsigned())
    };
    let by_name = |ids: &mut Vec<u32>| {
        let names: std::collections::BTreeMap<u32, Vec<u16>> = ids
            .iter()
            .map(|&g| (g, equipment_name(g).map(name).unwrap_or_default()))
            .collect();
        ids.sort_by(|a, b| wcsicmp(&names[a], &names[b]));
    };
    // `ftol` of the float price.
    let whole = |p: f32| neuron_core::num::trunc_to_i32(f64::from(p));
    let mut sections = Vec::new();
    if wanted.ships {
        let lines = collect_category(market, goods, GoodCategory::Ship)
            .into_iter()
            .filter_map(|g| {
                let hull = goods.find_by_id(goods.find_by_id(g)?.hull_good_id)?;
                let ship = data.archetypes.ships.get(&hull.ship_arch_id)?;
                Some(GoodsLine::Name(ship.eq_obj.root.ids_name.cast_unsigned()))
            })
            .collect();
        sections.push(GoodsSection {
            title: IDS_SHIPS,
            lines,
        });
    }
    if wanted.commodities {
        let mut ids = collect_category(market, goods, GoodCategory::Commodity);
        by_name(&mut ids);
        let lines = ids
            .into_iter()
            .filter_map(|g| {
                let arch = goods.good_to_arch(g);
                let ids_name = equipment.get(&arch)?.root.ids_name.cast_unsigned();
                let info = goods.find_by_archetype(arch)?;
                let p = price(market, info.id);
                (p <= info.good_buy_price).then_some(GoodsLine::Priced(ids_name, whole(p)))
            })
            .collect();
        sections.push(GoodsSection {
            title: IDS_COMMODITIES_SOLD,
            lines,
        });
        let lines = goods
            .goods()
            .iter()
            .filter(|g| g.arch_id != 0)
            .filter_map(|g| {
                let ids_name = equipment.get(&g.arch_id)?.root.ids_name.cast_unsigned();
                let info = goods.find_by_archetype(g.arch_id)?;
                let p = price(market, info.id);
                (p >= info.good_sell_price).then_some(GoodsLine::Priced(ids_name, whole(p)))
            })
            .collect();
        sections.push(GoodsSection {
            title: IDS_COMMODITIES_BOUGHT,
            lines,
        });
    }
    if wanted.equipment {
        let mut ids = collect_category(market, goods, GoodCategory::Equipment);
        by_name(&mut ids);
        let lines = ids
            .into_iter()
            .filter_map(|g| {
                let e = equipment.get(&goods.good_to_arch(g))?;
                (crate::neuronet::market::hp_type(e, equipment) != HP_MUNITION)
                    .then_some(GoodsLine::Name(e.root.ids_name.cast_unsigned()))
            })
            .collect();
        sections.push(GoodsSection {
            title: IDS_EQUIPMENT,
            lines,
        });
    }
    sections
}

#[derive(Default)]
struct Controls {
    close_button: Option<NodeId>,
    title: Option<NodeId>,
    text: Option<NodeId>,
}

impl Controls {
    fn create(ui: &mut Ui, id: NodeId) -> Self {
        Self {
            close_button: create_button_control(
                ui,
                id,
                b"PlayerInfoCloseButton",
                Some(CLOSE_MESH),
                &ButtonInit {
                    sound: Some(SELECT_SOUND),
                    position: v(0.397, 0.238, 0.0),
                    half_extents: v(0.018, 0.018, 0.0),
                    tooltip: 0x409,
                    ..ButtonInit::default()
                },
            ),
            title: create_text_control(
                ui,
                id,
                b"PlayerInfoTitle",
                &TextInit {
                    style: Some(b"PageHeader"),
                    position: v(-0.418, 0.256, 0.0),
                    width: 0.836,
                    height: 0.03,
                    ids: 0x389,
                    justification: 1,
                    corner_anchor: true,
                    ..TextInit::default()
                },
            ),
            text: create_rich_text_win(
                ui,
                id,
                b"PlayerInfoText",
                0.795,
                0.455,
                v(-0.409, 0.208, 0.0),
                true,
            ),
        }
    }
}

impl NnHelp {
    /// The card into the text (`ClearContent`, `AppendContent`).
    fn show_card(&self, ui: &mut Ui) {
        let card = match &self.object {
            Some(info) => {
                let (title, card) = self.object_card(ui, info);
                if let Some(t) = self.title {
                    ui.property(t, Property::SetText(Some(&title)));
                }
                card
            }
            None => self.docked_card(ui),
        };
        if let Some(text) = self.text {
            ui.with_widget(text, (), |w, _| {
                if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    r.clear_content();
                    r.append_content(&card);
                }
            });
        }
    }

    /// The goods sections the docked card asks for (each when its visit
    /// bit and the infocard map entry's value are set), none in space or
    /// without the base's infocard or its entry.
    #[must_use]
    pub fn goods_wanted(&self) -> GoodsWanted {
        let input = &self.input;
        let docked = input.docked && input.base_name_ids != 0 && input.system_name_ids != 0;
        match input.infocard {
            Some(entry) if docked && input.base_ids_info != 0 => {
                let visit = input.visit_flags;
                GoodsWanted {
                    commodities: visit & VISIT_COMMODITIES != 0 && entry.commodities != 0,
                    equipment: visit & VISIT_EQUIPMENT != 0 && entry.equipment != 0,
                    ships: visit & VISIT_SHIPS != 0 && entry.ships != 0,
                }
            }
            _ => GoodsWanted::default(),
        }
    }

    /// `NnHelpAppendBaseGoods`'s text: the card's style, then each section
    /// (`AppendSectionTitle`: style 0xf64, a line break, the title, the
    /// title tail, style 0x9ca4) with its lines or "none" (ids 0x67b).
    pub(crate) fn append_goods(ui: &Ui, card: &mut RenderDisplayList, sections: &[GoodsSection]) {
        if sections.is_empty() {
            return;
        }
        let utf16 = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let catalogs = ui.catalogs.as_deref();
        let ids = |card: &mut RenderDisplayList, ids: u32| {
            if let Some(c) = catalogs {
                let _ = load_ids(card, c, ids);
            }
        };
        card.push(RdlNode::Style(CARD_STYLE));
        for section in sections {
            card.push(RdlNode::Style(TITLE_STYLE));
            append_text_maybe_markup(card, &utf16(LINE_BREAK), false);
            ids(card, section.title);
            append_text_maybe_markup(card, &utf16(TITLE_TAIL), false);
            card.push(RdlNode::Style(CARD_STYLE));
            for line in &section.lines {
                match *line {
                    GoodsLine::Name(name) => {
                        ids(card, name);
                        append_text_maybe_markup(card, &utf16(ITEM_TAIL), false);
                    }
                    GoodsLine::Priced(name, price) => {
                        ids(card, name);
                        let mut text = utf16(PRICE_LEAD);
                        text.extend(super::repair::format_grouped_number(ui, price, -1));
                        text.extend(utf16(ITEM_TAIL));
                        append_text_maybe_markup(card, &text, false);
                    }
                }
            }
            if section.lines.is_empty() {
                ids(card, IDS_NONE);
            }
        }
    }

    /// `Create`'s card of a docked player without a target: the style,
    /// the base's and the system's names in ids 0x55c's format (nothing
    /// more without either), two line breaks and the base's infocard.
    fn docked_card(&self, ui: &Ui) -> RenderDisplayList {
        let mut card = RenderDisplayList::new();
        card.push(RdlNode::Style(CARD_STYLE));
        let input = &self.input;
        if !input.docked {
            self.space_card(ui, &mut card);
            return card;
        }
        if input.base_name_ids == 0 || input.system_name_ids == 0 {
            return card;
        }
        let catalogs = ui.catalogs.as_deref();
        let format = ids_text(catalogs, IDS_BASE_FORMAT, 0x80);
        let half = SCRATCH_CHARS / 2;
        let base_name = ids_text(catalogs, input.base_name_ids.cast_unsigned(), half);
        let system_name = ids_text(catalogs, input.system_name_ids.cast_unsigned(), half);
        let line = format_strings(&format, &[&base_name, &system_name]);
        append_text_maybe_markup(&mut card, &line, false);
        if input.base_ids_info != 0 {
            let utf16 = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
            append_text_maybe_markup(&mut card, &utf16(DOUBLE_LINE_BREAK), false);
            if let Some(c) = catalogs {
                let _ = load_ids(&mut card, c, input.base_ids_info.cast_unsigned());
            }
            if let Some(entry) = input.infocard {
                let visit = input.visit_flags;
                // The base's goods (`NnHelpAppendBaseGoods`), as the client
                // drew them for this card.
                if let Some(sections) = &self.goods {
                    Self::append_goods(ui, &mut card, sections);
                }
                if visit & VISIT_EXTRA != 0 && entry.extra_ids != 0 {
                    append_text_maybe_markup(&mut card, &utf16(EMPTY_PARAGRAPH), false);
                    if let Some(c) = catalogs {
                        let _ = load_ids(&mut card, c, entry.extra_ids.cast_unsigned());
                    }
                }
            }
        }
        card
    }
}

/// `ShowObjectInfo`'s ids: the unvisited text, the pilot, the attitude
/// and its three classes, the hull, the shield, the group and the user
/// waypoint.
const IDS_UNVISITED: u32 = 0xd6ef;
const IDS_PILOT: u32 = 0x454;
const IDS_ATTITUDE: u32 = 0x455;
const IDS_HOSTILE: u32 = 0x466;
const IDS_NEUTRAL: u32 = 0x467;
const IDS_FRIENDLY: u32 = 0x468;
const IDS_HULL: u32 = 0x457;
const IDS_SHIELD: u32 = 0x464;
const IDS_GROUP: u32 = 0x456;
const IDS_USER_WAYPOINT: u32 = 0x465;
/// The type bits of a loot object.
const TYPE_LOOT: u32 = 0x1000_0000;

/// `FormatPercentLine`: the number and a line break (the reference's
/// `"%d%\n"` prints no percent sign).
fn percent_line(value: i32) -> Vec<u16> {
    format!("{value}\n").encode_utf16().collect()
}

impl NnHelp {
    /// `ShowObjectInfo`'s title and card of `info`: unvisited, the type
    /// caption and ids 0xd6ef; else the name for the title and the lines
    /// the object has (the pilot, the attitude, the hull and shield, the
    /// group, the waypoint), a loot object's lines as its title, the kept
    /// infocard (the affiliation's or the loot's), then a `CEqObj`'s own
    /// infocard with its docking base's goods and the infocard map's extra
    /// infocard.
    fn object_card(&self, ui: &Ui, info: &ObjectInfo) -> (Vec<u16>, RenderDisplayList) {
        let catalogs = ui.catalogs.as_deref();
        let ids = |id: u32, chars: usize| ids_text(catalogs, id, chars);
        let utf16 = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let load = |card: &mut RenderDisplayList, id: u32| {
            if let Some(c) = catalogs {
                let _ = load_ids(card, c, id);
            }
        };
        let line_break = u16::from(b'\n');
        let mut card = RenderDisplayList::new();
        card.push(RdlNode::Style(CARD_STYLE));
        if info.visit & 1 == 0 {
            let title = char_upper(&ids(
                crate::hud::caption::object_type_ids(info.type_bits),
                0x80,
            ));
            let text = ids(IDS_UNVISITED, SCRATCH_CHARS);
            append_text_maybe_markup(&mut card, &text, false);
            return (title, card);
        }
        let mut title = char_upper(&ids(info.ids_name, 0x80));
        let mut text: Vec<u16> = Vec::new();
        let mut info_ids = 0;
        if let Some(pilot) = info.pilot.as_ref().filter(|p| !p.is_empty()) {
            text.extend(ids(IDS_PILOT, SCRATCH_CHARS));
            text.extend_from_slice(pilot);
            text.push(line_break);
        }
        if let Some(attitude) = info.attitude {
            text.extend(ids(IDS_ATTITUDE, SCRATCH_CHARS));
            let class = match attitude {
                -1 => IDS_HOSTILE,
                0 => IDS_NEUTRAL,
                1 => IDS_FRIENDLY,
                _ => 0,
            };
            if class != 0 {
                text.extend(ids(class, SCRATCH_CHARS));
            }
            text.push(line_break);
        }
        if let Some(hull) = info.hull {
            text.extend(ids(IDS_HULL, SCRATCH_CHARS));
            text.extend(percent_line(hull));
        }
        if let Some(shield) = info.shield {
            text.extend(ids(IDS_SHIELD, SCRATCH_CHARS));
            text.extend(percent_line(shield));
        }
        if info.group != 0 {
            text.extend(ids(IDS_GROUP, SCRATCH_CHARS));
            text.extend(ids(info.group, 0x80));
            text.push(line_break);
            if info.affiliation_card != 0 {
                text.push(line_break);
                info_ids = info.affiliation_card;
            }
        }
        match &info.waypoint {
            Some(WaypointLine::User(index)) => {
                text.extend(ids(IDS_USER_WAYPOINT, SCRATCH_CHARS));
                text.extend(percent_line(index.wrapping_add(1)));
            }
            Some(WaypointLine::Route(Some(marker))) => {
                text.extend_from_slice(marker);
                text.push(line_break);
            }
            Some(WaypointLine::Route(None)) | None => {}
        }
        if info.type_bits & TYPE_LOOT != 0 {
            title.clone_from(&text);
            if let Some(loot) = info.loot_info {
                info_ids = loot;
            }
        }
        if !text.is_empty() {
            append_text_maybe_markup(&mut card, &text, false);
        }
        if info_ids != 0 {
            load(&mut card, info_ids);
        }
        if info.vibe_infocard != 0 {
            load(&mut card, info.vibe_infocard);
            append_text_maybe_markup(&mut card, &utf16(LINE_BREAK), false);
            let entry = self
                .input
                .infocard_map
                .as_ref()
                .and_then(|m| m.get(&info.vibe_infocard).copied());
            if let Some(entry) = entry.filter(|_| info.docking_base != 0) {
                if let Some(sections) = &self.goods {
                    Self::append_goods(ui, &mut card, sections);
                }
                append_text_maybe_markup(&mut card, &utf16(LINE_BREAK), false);
                if info.visit & VISIT_EXTRA != 0 && entry.extra_ids != 0 {
                    load(&mut card, entry.extra_ids.cast_unsigned());
                    append_text_maybe_markup(&mut card, &utf16(LINE_BREAK), false);
                }
            }
        }
        (title, card)
    }

    /// The goods sections an object's card asks for: with its own
    /// infocard in the infocard map and a docking base, the visit bits
    /// alone pick them.
    fn object_goods_wanted(&self, info: &ObjectInfo) -> GoodsWanted {
        let found = info.vibe_infocard != 0
            && info.docking_base != 0
            && self
                .input
                .infocard_map
                .as_ref()
                .is_some_and(|m| m.contains_key(&info.vibe_infocard));
        if info.visit & 1 == 0 || !found {
            return GoodsWanted::default();
        }
        GoodsWanted {
            commodities: info.visit & VISIT_COMMODITIES != 0,
            equipment: info.visit & VISIT_EQUIPMENT != 0,
            ships: info.visit & VISIT_SHIPS != 0,
        }
    }

    /// `ShowObjectInfo(object)`: the object's card replaces the text
    /// (scrolled to the top) and its title the window's; the goods of its
    /// docking base are asked of the client as `Create`'s are.
    fn show_object_info(&mut self, ui: &mut Ui, id: NodeId, info: ObjectInfo) {
        self.goods = None;
        let wanted = self.object_goods_wanted(&info);
        if wanted.any() {
            ui.request(crate::client::ClientRequest::HelpGoods {
                window: id,
                base_id: info.docking_base,
                wanted,
            });
        }
        self.object = Some(info);
        self.show_card(ui);
        if let Some(text) = self.text {
            ui.with_widget(text, (), |w, ui| {
                if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    r.base.scroll_to_top(ui);
                }
            });
        }
    }
}

impl NnHelp {
    /// `Create`'s card in space without a target, with the player's ship:
    /// the system's name, ids 0x561 and the sector
    /// (`NavMapSectorName`), then the zone the player is in, its name
    /// after two line breaks and its info after an empty paragraph.
    fn space_card(&self, ui: &Ui, card: &mut RenderDisplayList) {
        let input = &self.input;
        let Some(position) = input.player_position else {
            return;
        };
        let catalogs = ui.catalogs.as_deref();
        let mut line = ids_text(
            catalogs,
            input.system_name_ids.cast_unsigned(),
            SCRATCH_CHARS,
        );
        line.extend(ids_text(catalogs, IDS_SPACE_LINE, SCRATCH_CHARS));
        line.extend(super::navmap::sector_name(
            ui,
            position,
            input.nav_map_scale,
        ));
        append_text_maybe_markup(card, &line, false);
        if let Some((name, info)) = input.zone {
            let utf16 = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
            append_text_maybe_markup(card, &utf16(DOUBLE_LINE_BREAK), false);
            if let Some(c) = catalogs {
                let _ = load_ids(card, c, name.cast_unsigned());
            }
            append_text_maybe_markup(card, &utf16(EMPTY_PARAGRAPH), false);
            if let Some(c) = catalogs {
                let _ = load_ids(card, c, info.cast_unsigned());
            }
        }
    }
}

impl Widget for NnHelp {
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
    /// `NN_Help::Create`: the mesh and its half extents, the close button,
    /// the title and the text; in space with a target, its card (nothing
    /// when it is lost), else the place's card into the text; no offset,
    /// at its position; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let _ = base::set_mesh(ui, id, &mut self.control, INFO_WINDOW_MESH, b"");
        let _ = self.control.half_extents_from_mesh();
        let mut made = Controls::default();
        ui.lend(id, self, |ui| made = Controls::create(ui, id));
        self.close_button = made.close_button;
        self.title = made.title;
        self.text = made.text;
        // In space, the ship's target fills the window: found, its text;
        // lost, nothing.
        if !self.input.docked
            && let Some(target) = self.input.target.clone()
        {
            if let Some(info) = target {
                self.show_object_info(ui, id, info);
            }
            base::set_offset(ui, id, self, Vector::ZERO);
            let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
            self.set_position(ui, id, position);
            return ui.base_create(id, parent);
        }
        // The goods need the base's market, which the client draws for the
        // card (`ClientMarketFill`'s `rand` per good) and hands back
        // ([`set_goods`]) at the window's boundary.
        let wanted = self.goods_wanted();
        if wanted.any() {
            ui.request(crate::client::ClientRequest::HelpGoods {
                window: id,
                base_id: self.input.base_id,
                wanted,
            });
        }
        self.show_card(ui);
        base::set_offset(ui, id, self, Vector::ZERO);
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        self.set_position(ui, id, position);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NN_Help` has no `Draw` of its own: `WinControl::Draw`, the info
    /// window's frame mesh `Create` set (`nn_help.cpp:356`), then the
    /// children.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        base::draw(ui, id, &self.control, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `NN_Help::Slot23`: 0xEF02 unlinks and deletes the window with its
    /// subtree; anything else is `WinControl`'s.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        if msg == 0xef02 {
            // The window's own destructor runs: it is back in its node.
            ui.lend(id, self, |ui| {
                ui.reparent(id, None);
                ui.delete_tree(id);
            });
            return true;
        }
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_Help::SetProperty`: a click (0x26) on the close button closes
    /// the bar's panel (`NnMainButtonOnModalOpen`) and answers 1; everything
    /// else answers 0 and nothing reaches `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.close_button => {
                ui.lend(id, self, super::main_button::on_modal_open);
                1
            }
            _ => 0,
        }
    }
}

/// The base's goods sections the client drew for the window `id`: the
/// card made again with them (as `Create` makes it with
/// `NnHelpAppendBaseGoods`).
pub fn set_goods(ui: &mut Ui, id: NodeId, sections: Vec<GoodsSection>) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(h) = w.as_any_mut().downcast_mut::<NnHelp>() {
            h.goods = Some(sections);
            h.show_card(ui);
        }
    });
}

/// `HudTarget::Slot16`'s refill: the open window `id` shows `info`
/// (`ShowObjectInfo`).
pub fn show_object(ui: &mut Ui, id: NodeId, info: ObjectInfo) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(h) = w.as_any_mut().downcast_mut::<NnHelp>() {
            h.show_object_info(ui, id, info);
        }
    });
}

/// `WINFACTORY<NN_Help>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnHelp::default()));
}

/// `WinFactoryCreate("NN_Help", "NN_Help", parent, 0)` with what the window
/// reads of the client at its `Create` (`input`): the bar makes it under
/// the panel's button.
pub fn make(ui: &mut Ui, parent: NodeId, input: HelpInput) -> Option<NodeId> {
    let window = NnHelp {
        input,
        ..NnHelp::default()
    };
    let id = ui.create(
        Box::new(window),
        Some(CLASS_NAME),
        Some(parent),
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

    #[test]
    fn the_base_object_comes_before_the_one_that_docks_with_it() {
        let object = |base: u32, dock_with: u32, ids_info: i32| SystemObject {
            base,
            dock_with,
            ids_info,
            ..SystemObject::default()
        };
        let objects = [object(0, 7, 20), object(7, 0, 10)];
        assert_eq!(base_info(&objects, 7), 10);
        // A base object without an infocard falls to the docking one.
        let objects = [object(7, 0, 0), object(0, 7, 20)];
        assert_eq!(base_info(&objects, 7), 20);
        assert_eq!(base_info(&objects, 8), 0);
    }

    /// The card's text runs, joined, with each paragraph node as `|`.
    fn card_text(card: &RenderDisplayList) -> String {
        card.nodes
            .iter()
            .filter_map(|n| match n {
                RdlNode::Text(t) | RdlNode::TextPtr(t) => Some(String::from_utf16_lossy(t)),
                RdlNode::Paragraph => Some("|".to_owned()),
                _ => None,
            })
            .collect()
    }

    fn strings_ui(strings: &[(u32, &str)]) -> Ui {
        use neuron_client::ui::widescreen::Surface;
        use neuron_core::catalog::{TextCatalog, TextCatalogs};
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut catalog = TextCatalog::new();
        for &(ids, text) in strings {
            catalog
                .add_string(u16::try_from(ids).unwrap(), text.encode_utf16().collect())
                .unwrap();
        }
        let mut catalogs = TextCatalogs::new();
        catalogs.register(Some(catalog));
        ui.catalogs = Some(Rc::new(catalogs));
        ui
    }

    /// `ShowObjectInfo`'s card: an unvisited solar's type and ids 0xd6ef;
    /// a ship's name for the title (upper case), its lines and its
    /// affiliation's infocard; a loot object's lines as its title and its
    /// contents' infocard; a `CEqObj`'s own infocard with the infocard
    /// map's extra infocard.
    #[test]
    fn the_object_card_has_the_lines_the_object_has() {
        let ui = strings_ui(&[
            (0x4a1, "Planet"),
            (IDS_UNVISITED, "Unexplored."),
            (IDS_PILOT, "Pilot: "),
            (IDS_ATTITUDE, "Attitude: "),
            (IDS_HOSTILE, "Hostile"),
            (IDS_HULL, "Hull: "),
            (IDS_SHIELD, "Shield: "),
            (IDS_GROUP, "Group: "),
            (IDS_USER_WAYPOINT, "Waypoint "),
            (20, "Wolf Fighter"),
            (21, "Wolves"),
            (22, "Outlaws."),
            (23, "Cargo pod"),
            (24, "Gold."),
            (25, "A station."),
            (26, "Its history."),
        ]);
        let help = NnHelp::default();
        let unvisited = ObjectInfo {
            type_bits: 0x2,
            visit: 0x20,
            ids_name: 20,
            ..ObjectInfo::default()
        };
        let (title, card) = help.object_card(&ui, &unvisited);
        assert_eq!(String::from_utf16_lossy(&title), "PLANET");
        assert_eq!(card_text(&card), "Unexplored.");

        let ship = ObjectInfo {
            type_bits: 0x1_0000,
            visit: 1,
            ids_name: 20,
            pilot: Some(Vec::new()),
            attitude: Some(-1),
            hull: Some(66),
            shield: Some(40),
            group: 21,
            affiliation_card: 22,
            ..ObjectInfo::default()
        };
        let (title, card) = help.object_card(&ui, &ship);
        assert_eq!(String::from_utf16_lossy(&title), "WOLF FIGHTER");
        assert_eq!(
            card_text(&card),
            "Attitude: Hostile|Hull: 66|Shield: 40|Group: Wolves| |Outlaws."
        );

        let loot = ObjectInfo {
            type_bits: TYPE_LOOT,
            visit: 1,
            ids_name: 23,
            waypoint: Some(WaypointLine::User(2)),
            loot_info: Some(24),
            ..ObjectInfo::default()
        };
        let (title, card) = help.object_card(&ui, &loot);
        assert_eq!(String::from_utf16_lossy(&title), "Waypoint 3\n");
        assert_eq!(card_text(&card), "Waypoint 3|Gold.");

        let mut help = NnHelp::default();
        help.input.infocard_map = Some(Rc::new(BTreeMap::from([(
            25,
            InfocardMapEntry {
                extra_ids: 26,
                equipment: 1,
                commodities: 1,
                ships: 1,
            },
        )])));
        let station = ObjectInfo {
            type_bits: 0x40,
            visit: 0x1 | VISIT_EXTRA | VISIT_COMMODITIES,
            ids_name: 20,
            vibe_infocard: 25,
            docking_base: 9,
            ..ObjectInfo::default()
        };
        let (_, card) = help.object_card(&ui, &station);
        assert_eq!(card_text(&card), "A station. | |Its history. |");
        assert_eq!(
            help.object_goods_wanted(&station),
            GoodsWanted {
                commodities: true,
                equipment: false,
                ships: false
            }
        );
        // Without a docking base, no goods and no extra infocard.
        let undocking = ObjectInfo {
            docking_base: 0,
            ..station
        };
        assert_eq!(
            card_text(&help.object_card(&ui, &undocking).1),
            "A station. |"
        );
        assert!(!help.object_goods_wanted(&undocking).any());
    }

    /// In space the card names the system, the sector and the zone the
    /// player is in (`nn_help.cpp:514-545`); without the player's ship it
    /// is empty.
    #[test]
    fn in_space_the_card_names_the_system_the_sector_and_the_zone() {
        let mut strings: Vec<(u32, String)> = vec![
            (IDS_SPACE_LINE, " System, ".to_owned()),
            (0x54d, "Sector %s%s".to_owned()),
            (1, "New York".to_owned()),
            (20, "Badlands".to_owned()),
            (21, "Dust.".to_owned()),
        ];
        for n in 0..9 {
            strings.push((0x515 + n, (n + 1).to_string()));
            strings.push((
                0x506 + n,
                char::from(b'A' + u8::try_from(n).unwrap()).to_string(),
            ));
        }
        let strings: Vec<(u32, &str)> = strings.iter().map(|(i, t)| (*i, t.as_str())).collect();
        let ui = strings_ui(&strings);
        let mut help = NnHelp {
            input: HelpInput {
                system_name_ids: 1,
                player_position: Some(Vector {
                    x: 40_000.0,
                    y: 0.0,
                    z: -40_000.0,
                }),
                ..HelpInput::default()
            },
            ..NnHelp::default()
        };
        assert_eq!(
            card_text(&help.docked_card(&ui)),
            "New York System, Sector 3F"
        );
        // The map's scale scales the position before the bands.
        help.input.nav_map_scale = Some(0.5);
        assert_eq!(
            card_text(&help.docked_card(&ui)),
            "New York System, Sector 4E"
        );
        help.input.zone = Some((20, 21));
        assert_eq!(
            card_text(&help.docked_card(&ui)),
            "New York System, Sector 4E | |Badlands|Dust."
        );
        help.input.player_position = None;
        assert_eq!(card_text(&help.docked_card(&ui)), "");
    }

    /// A record each time a section has seen all three values; a section
    /// without one of them makes none, and the values carry over.
    #[test]
    fn the_mission_created_solars_need_all_three_values() {
        let solars = load_mission_created_solars(
            b"[MissionCreatedSolar]\nbase = fc02_03_Base\npos = 10000, 0, 10000\nids_info = 66227\n\
              [MissionCreatedSolar]\nbase = ep01_02_base\nids_info = 65595\n\
              [Other]\nbase = x\n\
              [MissionCreatedSolar]\npos = 1, 2, 3\nids_info = 7.9\nbase = he01_04_base\n",
        );
        assert_eq!(
            solars,
            [
                MissionCreatedSolar {
                    base_id: neuron_core::id::create_id(b"fc02_03_Base"),
                    pos: v(10000.0, 0.0, 10000.0),
                    ids_info: 66227,
                },
                MissionCreatedSolar {
                    base_id: neuron_core::id::create_id(b"he01_04_base"),
                    pos: v(1.0, 2.0, 3.0),
                    ids_info: 7,
                },
            ]
        );
    }

    #[test]
    fn the_infocard_map_keeps_a_keys_first_line_and_defaults_its_flags() {
        let map = load_infocard_map(
            b"[InfocardMapTable]\nMap = 65759, 65760\nMap = 65759, 1\nMap = 7, 8, 0, , 0\n[Other]\nMap = 9, 9\n",
        );
        assert_eq!(map.len(), 2);
        assert_eq!(
            map[&65759],
            InfocardMapEntry {
                extra_ids: 65760,
                equipment: 1,
                commodities: 1,
                ships: 1
            }
        );
        assert_eq!(
            map[&7],
            InfocardMapEntry {
                extra_ids: 8,
                equipment: 0,
                commodities: 1,
                ships: 0
            }
        );
    }
}
