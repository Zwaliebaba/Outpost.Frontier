//! The NeuroNet's information window (`nn_help.cpp`, the factory class
//! "NN_Help"): the panel the bar's info button (`USER_HELP`, panel 0x6a)
//! opens, with what the player knows of the ship's target, the base the
//! player is docked at or the place in space, in a rich-text window.
//!
//! The port so far: the construction and, docked without a target, the
//! base's card (`Create`: the base's and the system's names in ids 0x55c's
//! format, two line breaks and the base's infocard) over what its owner
//! gives it ([`HelpInput`]), slot 23's close (0xEF02) and `SetProperty`'s
//! answers. Left for later (D1161): the ship's target (`ShowObjectInfo`,
//! and the HUD target panel's refill), the text in space (the system, the
//! sector and the zone), the infocard map's sections of a docked base (the
//! base's goods, `NnHelpAppendBaseGoods`, and the extra infocard, which
//! the player's visit flags gate), a mission-created base's infocard, and
//! the close button's click (`NnMainButtonOnModalOpen`).

use std::collections::BTreeMap;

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

use super::arrival_text::{format_strings, ids_text};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Help";
const CLASS_NAME: &str = "NN_Help";
/// The bar's panel id (`NN_MainButton::OnEvent`'s 0x6a).
pub const PANEL_ID: i32 = 0x6a;

const INFO_WINDOW_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";
/// The card's style.
const CARD_STYLE: u16 = 0x9ca4;
/// The docked card's first line: the base's and the system's names.
const IDS_BASE_FORMAT: u32 = 0x55c;
/// `G_NnTextScratchCapacity`, in characters.
const SCRATCH_CHARS: usize = 0x1000;
/// `kDoubleLineBreak` and `kEmptyParagraph`.
const DOUBLE_LINE_BREAK: &str = "\n\n";
const EMPTY_PARAGRAPH: &str = "<RDL><TEXT><PARA/></TEXT></RDL>";
/// The visit bits of the card's sections: the extra infocard, the
/// commodities, the equipment and the ships for sale.
const VISIT_EXTRA: u8 = 0x02;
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

/// `Create`'s two passes over the player's system's objects for the
/// player's base `base_id`: the first object whose `base` is it; when it
/// has no `ids_info` (or there is none), the first that docks with it
/// replaces it. The match gives the card's infocard and its visit bits.
/// (A mission-created base's infocard is D1161's.)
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
    /// `Create`'s card of a docked player without a target: the style,
    /// the base's and the system's names in ids 0x55c's format (nothing
    /// more without either), two line breaks and the base's infocard.
    fn docked_card(&self, ui: &Ui) -> RenderDisplayList {
        let mut card = RenderDisplayList::new();
        card.push(RdlNode::Style(CARD_STYLE));
        let input = &self.input;
        if !input.docked || input.base_name_ids == 0 || input.system_name_ids == 0 {
            // In space: the system, the sector and the zone (D1161).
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
                // The base's goods (`NnHelpAppendBaseGoods`: the ships for
                // sale, the commodities bought and sold here, the
                // equipment), each when its visit bit and the entry's value
                // are set: D1161.
                let _sections = (
                    visit & VISIT_COMMODITIES != 0 && entry.commodities != 0,
                    visit & VISIT_EQUIPMENT != 0 && entry.equipment != 0,
                    visit & VISIT_SHIPS != 0 && entry.ships != 0,
                );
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
    /// the title and the text, the card into the text; no offset, at its
    /// position; then `Win3D`'s. (The ship's target in space: D1161.)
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
        let card = self.docked_card(ui);
        if let Some(text) = self.text {
            ui.with_widget(text, (), |w, _| {
                if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    r.clear_content();
                    r.append_content(&card);
                }
            });
        }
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
    /// `NN_Help::SetProperty`: a click (0x26) on the close button answers 1
    /// (its `NnMainButtonOnModalOpen` is D1161's); everything else answers 0
    /// and nothing reaches `WinControl`'s.
    fn property(&mut self, _ui: &mut Ui, _id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.close_button => 1,
            _ => 0,
        }
    }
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
