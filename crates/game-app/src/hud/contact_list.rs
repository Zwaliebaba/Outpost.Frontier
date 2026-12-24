//! `HUD_ContactList` (`hud_contact_list.cpp`, the `[ContactList]` section
//! of `hud.ini`): the list the target panel shows open in its modes 0 (the
//! contacts) and 2 (the formation), up to eight rows of icon, range and
//! name with a scroll bar, five filter buttons and the formation list's
//! title.
//!
//! The port so far: the construction (`HUD_ContactList::HUD_ContactList`
//! and `Create`), the update (`Update` behind `HudIsMousePickBlocked`),
//! the following of the target panel's mode in the HUD's render
//! (`Render`), the draw's rebuild over the client's objects
//! ([`rebuild`], [`source`]; run before the draw by [`prepare`]) and its
//! layout pass, the filters' and the scroll bar's messages
//! (`SetProperty`), and the next and previous row's commands (`OnEvent`,
//! `SelectEntry`), whose selection the client applies
//! ([`take_selection`]), the rows' clicks, `UpdateInactive`, and the
//! draw's names, labels and colours over the rows' objects as the client
//! reads them each frame ([`label`], [`source::read_looks`]). The comm's
//! chat icon is D1126's.
//!
use neuron_client::ui::children::{
    ButtonInit, TextInit, create_button_control, create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::scroll::UiScroll;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::page::EntryPayload;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_client::ui::widescreen::Anchor;
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};

use std::collections::BTreeMap;

use neuron_client::text::font::FontId;
use neuron_client::ui::pulse::palette;

use super::HudItem;

pub mod label;
pub mod rebuild;
pub mod source;

/// The factory's section and the element's name.
pub const SECTION: &[u8] = b"ContactList";
/// The window's name and class name.
pub const NAME: &[u8] = b"HUD_ContactList";
/// The events the window registers: the next and the previous contact.
pub const EVENTS: [u32; 2] = [0x1d, 0x1e];
/// The rows.
pub const ROWS: usize = 8;

/// `kRebuildSeconds`.
const REBUILD_SECONDS: f32 = 3.0;
/// `kLabelScale`, the name text's width.
const LABEL_SCALE: f32 = 0.16;
/// `kRowStep`.
const ROW_STEP: f32 = 0.018;
/// `kRowTop` (0xbb031268).
const ROW_TOP: f32 = f32::from_bits(0xbb03_1268);
/// `kRangeRowOffset`, `kNameRowOffset`.
const RANGE_ROW_OFFSET: f32 = 0.0075;
const NAME_ROW_OFFSET: f32 = 0.015;
/// `kIconRowTop` (0x3a831270).
const ICON_ROW_TOP: f32 = f32::from_bits(0x3a83_1270);

/// A double expression stored to a `float` (T11).
#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// The filter buttons: name, mesh, x and tool tip, in `Create`'s order.
const FILTERS: [(&[u8], &[u8], f32, i32); 5] = [
    (
        b"ImportantFilterButton",
        b"interface\\HUD\\HUD_contactimportant.3db",
        -0.128,
        0x623,
    ),
    (
        b"ShipsFilterButton",
        b"interface\\HUD\\HUD_contactship.3db",
        -0.094,
        0x4fc,
    ),
    (
        b"SolarFilterButton",
        b"interface\\HUD\\HUD_contactstation.3db",
        -0.06,
        0x4fd,
    ),
    (
        b"LootFilterButton",
        b"interface\\HUD\\HUD_contactloot.3db",
        -0.026,
        0x520,
    ),
    (
        b"AllFilterButton",
        b"interface\\HUD\\HUD_contactall.3db",
        0.008,
        0x624,
    ),
];

/// The children `Create` makes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Controls {
    /// "FormationTitle".
    pub formation_title: Option<NodeId>,
    /// "ContactListRangeText%d".
    pub range_texts: [Option<NodeId>; ROWS],
    /// "ContactListNameText%d".
    pub name_texts: [Option<NodeId>; ROWS],
    /// "ContactListIcon%d".
    pub icons: [Option<NodeId>; ROWS],
    /// The important, ships, solar, loot and all filter buttons.
    pub filters: [Option<NodeId>; 5],
    /// "ContactListScroll".
    pub scroll: Option<NodeId>,
}

/// The window (`HUD_ContactList`'s `WinControl` face).
#[derive(Default)]
pub struct HudContactList {
    pub control: WinControl,
    pub c: Controls,
    /// `ScrollPos`: the first visible row.
    pub scroll_pos: u32,
    /// `RebuildTimer`.
    pub rebuild_timer: f32,
    /// `FilterMode`: 0 important, 1 ships, 2 solars, 3 loot, 4 all.
    pub filter_mode: i32,
    /// `bDirty`.
    pub dirty: bool,
    /// The best paths' objectives count the list last saw
    /// ([`crate::best_path::BestPaths::route_generation`]): a change marks
    /// it dirty, as `G_bHudContactListRefreshRequested` does in `Draw`
    /// (PT50); `None` until the first frame the list draws.
    pub route_seen: Option<u32>,
    /// `LastPanelMode`: the target panel's mode the list last followed.
    pub last_panel_mode: i32,
    /// A change of the target panel's mode that [`prepare`] took for
    /// `Render` this frame, whose filter buttons and title `Render` still
    /// sets ([`HudContactList::follow_panel_mode`]).
    pub panel_mode_taken: bool,
    /// `NameRefreshTimer`.
    pub name_refresh_timer: f32,
    /// `Contacts`: the rows the last rebuild made.
    pub entries: Vec<rebuild::ContactEntry>,
    /// The frame's draw lays the rows out again (`bRebuilt`).
    pub rebuilt: bool,
    /// The frame's draw runs (its gate, [`prepare`]).
    pub drawn: bool,
    /// `G_ContactListLastScroll`: the first row the last layout showed,
    /// -1 before any.
    pub last_scroll: i64,
    /// The player's object id and its ship's target's, as the client last
    /// handed them ([`prepare`]): what `OnEvent` and `SelectEntry` read.
    pub player_id: u32,
    pub target_id: Option<u32>,
    /// The comm's watched speakers (`HudCommIsWatchedObjectId`), set each
    /// frame from the receiver.
    pub comm_watched: [u32; 2],
    /// A row selected (`SendSelectTarget`'s object id), for the client to
    /// apply with the player's ship ([`take_selection`]).
    pub pending_select: Option<u32>,
    /// The waypoint rows selected (their kind, 4 or 3, and index), for the
    /// HUD's waypoint ([`take_waypoint_selections`]).
    pub pending_waypoints: Vec<(i32, i32)>,
    /// The player's waypoints' `AutoId`s as the last rebuild read them,
    /// for their rows' names.
    pub waypoint_ids: Vec<i32>,
    /// The waypoints, best path and HUD waypoint as the last rebuild read
    /// them, for the waypoint rows' target highlight.
    pub waypoint_targets: rebuild::WaypointTargets,
    /// The rows' objects as the draw reads them this frame, by id
    /// ([`set_looks`]); a gone object has none.
    pub looks: BTreeMap<u32, label::RowLook>,
    /// The player's system, for a ring's location line.
    pub system: Option<crate::hud::caption::CaptionSystem>,
    /// The client objects' labels (`Font::String` +0x48), by object id.
    pub labels: BTreeMap<u32, label::ObjectLabel>,
    /// `RowLabels`: the object whose label each row lends its name text
    /// in the draw.
    pub row_labels: [Option<u32>; ROWS],
    /// `HudSmallFont` and `PlayerNameFont` (`FindMenuFontImp`).
    pub fonts: (Option<FontId>, Option<FontId>),
    /// `GetPlayerCharacterNamebaseline`, the player's own row's name (the
    /// formation list's), taken with the rows' objects ([`set_looks`]).
    pub own_name: Vec<u16>,
}

impl HudContactList {
    /// `HUD_ContactList::OnEvent` (`USER_NEXT_TARGET` 0x1d,
    /// `USER_PREV_TARGET` 0x1e), for a player ship in space (`gates`):
    /// with rows, the row after (before) the target's (`IsEntryTarget`:
    /// its object, or a waypoint's row with the HUD waypoint on it or its
    /// object the target), wrapping and stepping over the player's own row
    /// once; without a listed target the first row.
    pub fn on_event(&mut self, msg: u32, gates: super::EventGates) -> bool {
        if gates.mouse_pick_blocked || !gates.player_ship {
            return false;
        }
        let count = self.entries.len();
        if count == 0 {
            return false;
        }
        if let Some(target) = self.target_id
            && let Some(found) = self.entries.iter().position(|e| {
                (e.object.is_some() && e.id == target)
                    || self.waypoint_targets.is_entry_target(e, target, true)
            })
        {
            let step = |row: usize, forward: bool| {
                if forward {
                    if row + 1 >= count { 0 } else { row + 1 }
                } else if row == 0 {
                    count - 1
                } else {
                    row - 1
                }
            };
            let forward = match msg {
                0x1d => true,
                0x1e => false,
                _ => return false,
            };
            let mut row = step(found, forward);
            if self.entries[row].id == self.player_id {
                row = step(row, forward);
            }
            self.select_entry(row);
            return true;
        }
        self.select_entry(0);
        true
    }

    /// The row (0 to 7) whose icon, range or name text `node` is.
    fn row_of(&self, node: NodeId) -> Option<usize> {
        (0..ROWS).find(|&r| {
            [self.c.icons[r], self.c.range_texts[r], self.c.name_texts[r]].contains(&Some(node))
        })
    }

    /// `SelectEntry(index)`: a player waypoint's row selects it
    /// (`HudWaypointSelectPlayerWaypoint`), a best-path point's
    /// (`HudWaypointSelectBestPath`), on the entry's index; an object's row
    /// targets the object (`SendSelectTarget`) unless it is the player.
    fn select_entry(&mut self, index: usize) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        if entry.kind == 4 || entry.kind == 3 {
            self.pending_waypoints.push((entry.kind, entry.index));
            return;
        }
        if entry.id == self.player_id {
            return;
        }
        self.pending_select = Some(entry.id);
    }
}

/// The row a command or a click selected since the last call: the object
/// id `SendSelectTarget` names (the select-target command 0x1c).
pub fn take_selection(ui: &mut Ui, window: NodeId) -> Option<u32> {
    ui.widget_mut::<HudContactList>(window)
        .and_then(|l| l.pending_select.take())
}

/// The waypoint rows selected since the last call, in order.
pub fn take_waypoint_selections(ui: &mut Ui, window: NodeId) -> Vec<(i32, i32)> {
    ui.widget_mut::<HudContactList>(window)
        .map(|l| std::mem::take(&mut l.pending_waypoints))
        .unwrap_or_default()
}

fn text_init(style: &'static [u8], position: Vector, width: f32, height: f32) -> TextInit<'static> {
    TextInit {
        style: Some(style),
        position,
        width,
        height,
        ..TextInit::default()
    }
}

/// `WinControl::CreateUIScroll`: the payload (the sizes, the range and
/// page as floats, a step of 1), then the scroll offset, the value 0 and
/// the direction.
#[allow(clippy::too_many_arguments, clippy::cast_precision_loss)]
fn create_ui_scroll(
    ui: &mut Ui,
    parent: NodeId,
    name: &[u8],
    position: Vector,
    width: f32,
    height: f32,
    min: i32,
    max: i32,
    page: i32,
    horizontal: bool,
) -> Option<NodeId> {
    let payload = EntryPayload::ScrollCycle {
        right: width,
        bottom: height,
        extra: [min as f32, max as f32, page as f32, 1.0],
        flag: horizontal,
    };
    let id = ui.create_by_class(
        Some(name),
        b"UIScroll",
        Some(parent),
        &mut Payload::Page(&payload),
    )?;
    ui.with_widget(id, (), |w, ui| {
        if let Some(s) = w.as_any_mut().downcast_mut::<UiScroll>() {
            s.set_scroll_offset(ui, id, position);
            s.set_value(0.0);
            s.horizontal = horizontal;
        }
    });
    Some(id)
}

fn row_name(prefix: &str, index: usize) -> Vec<u8> {
    format!("{prefix}{index}").into_bytes()
}

impl Controls {
    /// `HUD_ContactList::Create`'s children, in its order.
    fn create(ui: &mut Ui, id: NodeId) -> Self {
        // The formation list's title, hidden.
        let mut c = Controls {
            formation_title: create_text_control(
                ui,
                id,
                b"FormationTitle",
                &TextInit {
                    ids: 0x60d,
                    justification: 1,
                    corner_anchor: true,
                    ..text_init(b"PageHeader", Vector::new(-0.189, 0.043, 0.0), 0.269, 0.015)
                },
            ),
            ..Controls::default()
        };
        if let Some(n) = c.formation_title.and_then(|t| ui.node_mut(t)) {
            n.flags &= 0xfc;
        }

        for (index, row) in (0u8..).zip(0..ROWS) {
            // FILD / FMUL / FSUBR: the row's top, kept unrounded for the
            // range text and stored as a float for the name text.
            let top = f64::from(ROW_TOP) - f64::from(index) * f64::from(ROW_STEP);
            let range_pos = Vector::new(-0.126, r(top + f64::from(RANGE_ROW_OFFSET)), 0.0);
            let range = create_text_control(
                ui,
                id,
                &row_name("ContactListRangeText", row),
                &TextInit {
                    justification: 1,
                    ..text_init(b"HudSmall", range_pos, 0.043, 0.015)
                },
            );
            if let Some(range) = range {
                ui.property(range, Property::Other(0x24, 1, 0));
            }
            c.range_texts[row] = range;

            let name_pos = Vector::new(
                -0.107,
                r(f64::from(r(top)) + f64::from(NAME_ROW_OFFSET)),
                0.0,
            );
            let name = create_text_control(
                ui,
                id,
                &row_name("ContactListNameText", row),
                &TextInit {
                    corner_anchor: true,
                    ..text_init(b"HudSmall", name_pos, LABEL_SCALE, ROW_STEP)
                },
            );
            if let Some(name) = name {
                if let Some(t) = ui.widget_mut::<TextControlWidget>(name) {
                    t.text.control.home_offset = name_pos;
                }
                ui.property(name, Property::Other(0x24, 1, 0));
                if let Some(t) = ui.widget_mut::<TextControlWidget>(name) {
                    t.text.text.set_max_lines(1);
                }
            }
            c.name_texts[row] = name;
        }

        let icon_half = Vector::new(0.006, 0.006, 0.0);
        for (index, row) in (0u8..).zip(0..ROWS) {
            let y = r(f64::from(ICON_ROW_TOP) - f64::from(index) * f64::from(ROW_STEP));
            c.icons[row] = create_button_control(
                ui,
                id,
                &row_name("ContactListIcon", row),
                Some(b"Interface\\hud\\HUD_contactwaypoint.3db"),
                &ButtonInit {
                    sound: Some(b"ui_select_item"),
                    position: Vector::new(-0.17, y, 0.0),
                    half_extents: icon_half,
                    action_button: 1,
                    tooltip: 1,
                    ..ButtonInit::default()
                },
            );
        }

        let filter_half = Vector::new(0.014, 0.014, 0.0);
        for (slot, (name, mesh, x, tooltip)) in c.filters.iter_mut().zip(FILTERS) {
            *slot = create_button_control(
                ui,
                id,
                name,
                Some(mesh),
                &ButtonInit {
                    sound: Some(b"ui_filter_select"),
                    position: Vector::new(x, 0.024, 0.0),
                    half_extents: filter_half,
                    action_button: 1,
                    tooltip,
                    ..ButtonInit::default()
                },
            );
        }
        // The "all" button is hidden in single player (`SinglePlayer()`, the
        // port's only client yet); `Create` hides every child after it
        // either way.
        if let Some(all) = c.filters[4] {
            ui.property(all, Property::Hidden(true));
        }

        c.scroll = create_ui_scroll(
            ui,
            id,
            b"ContactListScroll",
            Vector::new(-0.267, -0.234, -1.0),
            0.016,
            0.118,
            0,
            5,
            8,
            false,
        );
        c
    }
}

impl Widget for HudContactList {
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
    /// `HUD_ContactList::Create`: the icon meshes preloaded into the mesh
    /// loader's model cache (`MeshLoader::preload`), the title, the
    /// rows, the filter buttons and the scroll bar, the offset (-0.323,
    /// -0.241, -1), the position again, every child hidden, the two events,
    /// then `Win3D::Create`. The icons' montage tiles are the draw's.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        // `Win3DModelCachePreload` of each icon: the draw's row icons find
        // their archetypes without loading.
        // The chat icon too (PT51): the reference finds its montage tile
        // here (`FindButtonMontageTile`); the port's draw must not load a
        // mesh while the renderer is drawing.
        if let Some(loader) = ui.mesh_loader.as_mut() {
            for path in ICON_PATHS.into_iter().chain([CHAT_ICON_PATH]) {
                let _ = loader.preload(path, b"");
            }
        }
        let mut made = Controls::default();
        ui.lend(id, self, |ui| made = Controls::create(ui, id));
        self.c = made;
        base::set_offset(ui, id, self, Vector::new(-0.323, -0.241, -1.0));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        base::set_position(ui, id, &mut self.control, position);
        base::set_hidden_with_children(ui, id, true);
        for event in EVENTS {
            ui.services.register_event(id, event);
        }
        ui.base_create(id, parent)
    }
    /// `HUD_ContactList::Update`: `Win3D`'s child walk unless the mouse
    /// pick is blocked ([`mouse_pick_blocked`]).
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if !mouse_pick_blocked(ui) {
            ui.base_update(id);
        }
    }
    /// `HUD_ContactList::UpdateInactive`: shown again, every child with
    /// it, while the target panel's mode is 0 or 2 with the cursor, the
    /// player and no letterbox; then `Win3D::UpdateInactive`.
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        let mode = ui
            .find_by_name(super::target::NAME)
            .and_then(|t| ui.widget::<super::target::HudTarget>(t))
            .map_or(3, |t| t.get_mode(false));
        if (mode == 0 || mode == 2)
            && ui.cursor_drawn
            && ui.services.player_ship()
            && !ui.services.letterbox_visible()
        {
            base::set_hidden_with_children(ui, id, false);
        }
        ui.base_update_inactive(id);
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The labels the list keeps for the client's objects give their font
    /// pages back (the objects' destruction frees them in the reference,
    /// which leaves the space state with the list), then `WinControl`'s
    /// destructor.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        for mut label in std::mem::take(&mut self.labels).into_values() {
            label.text.clear_contents(ui);
        }
        base::on_delete(ui, id, &mut self.control);
    }
    /// `HUD_ContactList::Draw`: with the gate [`prepare`] took, the rows'
    /// labels dropped, the selected filter button highlighted, the rows
    /// laid out again after a rebuild or a scroll or else refreshed, then
    /// the children with the labels lent to the rows ([`Self::draw_rows`]).
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if !std::mem::take(&mut self.drawn) {
            return;
        }
        self.row_labels = [None; ROWS];
        // The reference's order: important, ships, solar, all, loot.
        for (slot, mode) in [(0, 0), (1, 1), (2, 2), (4, 4), (3, 3)] {
            if let Some(button) = self.c.filters[slot] {
                let on = usize::from(self.filter_mode == mode);
                ui.property(button, Property::Other(0xc, on, 0));
            }
        }
        let rebuilt = std::mem::take(&mut self.rebuilt);
        self.draw_rows(ui, id, host, rebuilt);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `HUD_ContactList::SetProperty`: a filter button's click sets the
    /// filter and marks the list dirty (unless the pick is blocked); the
    /// scroll bar's move sets the first row; a row's click selects its
    /// contact, and a double click also sets the target panel to the
    /// target view. Nothing reaches `WinControl`'s handler.
    fn property(&mut self, ui: &mut Ui, _id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: 0x26, from, ..
            } => {
                if mouse_pick_blocked(ui) {
                    return 0;
                }
                // The buttons in the reference's order: important, ships,
                // solar, all, loot; `filters` holds important, ships,
                // solar, loot, all.
                let modes = [(0, 0), (1, 1), (2, 2), (4, 4), (3, 3)];
                for (slot, mode) in modes {
                    if self.c.filters[slot] == Some(from) {
                        self.filter_mode = mode;
                        self.dirty = true;
                        return 1;
                    }
                }
                // A row's icon, range or name: its contact selected, UI
                // sound 0.
                if let Some(row) = self.row_of(from) {
                    self.select_entry(self.scroll_pos as usize + row);
                    ui.services.play_or_rewind_ui_sound_slot(0);
                    return 1;
                }
                0
            }
            // A row's double click (no pick test): its contact selected and
            // the target panel set to the target view.
            Property::FromChild {
                msg: 0x27, from, ..
            } => {
                let Some(row) = self.row_of(from) else {
                    return 0;
                };
                self.select_entry(self.scroll_pos as usize + row);
                if let Some(t) = ui
                    .find_by_name(super::target::NAME)
                    .and_then(|t| ui.widget_mut::<super::target::HudTarget>(t))
                {
                    t.set_mode(1);
                }
                ui.services.play_or_rewind_ui_sound_slot(0);
                1
            }
            Property::ScrollChanged(from, value) => {
                if !mouse_pick_blocked(ui) && self.c.scroll == Some(from) {
                    self.scroll_pos = value.cast_unsigned();
                }
                0
            }
            _ => 0,
        }
    }
}

/// `kContactChatIconPath`: the row icon of an object the comm watches.
pub const CHAT_ICON_PATH: &[u8] = b"interface\\HUD\\HUD_chat.3db";

/// `kContactIconPaths`: the icon of each row kind.
pub const ICON_PATHS: [&[u8]; 16] = [
    b"interface\\HUD\\HUD_contactship.3db",
    b"interface\\HUD\\HUD_contactplanet.3db",
    b"interface\\HUD\\HUD_contactstation.3db",
    b"interface\\HUD\\HUD_contactwaypoint.3db",
    b"interface\\HUD\\HUD_contactwaypoint.3db",
    b"interface\\HUD\\HUD_contactbattleship.3db",
    b"interface\\HUD\\HUD_contactjumpgate.3db",
    b"interface\\HUD\\HUD_contacttradelane.3db",
    b"interface\\HUD\\HUD_contactfrieghter.3db",
    b"interface\\HUD\\HUD_contacttransport.3db",
    b"interface\\HUD\\HUD_contactnomad.3db",
    b"interface\\HUD\\HUD_contactloot.3db",
    b"interface\\HUD\\HUD_contactweaponplat.3db",
    b"interface\\HUD\\HUD_contactlootabledepot.3db",
    b"interface\\HUD\\HUD_contactotherplayers.3db",
    b"interface\\HUD\\HUD_contactgroup.3db",
];

/// `kContactTooltipIds`: the icon's tool tip of each row kind.
pub const TOOLTIP_IDS: [i32; 16] = [
    0x44a, 0x44b, 0x44c, 0x44d, 0x44e, 0x46e, 0x46f, 0x4fa, 0x502, 0x503, 0x504, 0x520, 0x56c,
    0x56d, 0x60e, 0x60f,
];

/// `kNameRefreshSeconds`.
const NAME_REFRESH_SECONDS: f32 = 30.0;

/// `kGroupNameDrop`: another group member's name drops a little.
const GROUP_NAME_DROP: f64 = 0.004;

/// `Draw`'s first part, run where the world is at hand, before the
/// frame's draw: with the interface and HUD options on, the cursor, the
/// player and no letterbox, the timers stepped by `frame_time` (the capped
/// frame time), the waypoints the draw reads (`targets`: the rows' names
/// and `IsEntryTarget`, read each frame as the draw reads them) and, every
/// three seconds or when dirty, the rows rebuilt from `source` (made only
/// then). `player` is the player's object id and its ship's target's,
/// which the list's commands read.
///
/// `hud_renders`: the HUD's elements render this frame
/// (`HudElementListRender`, in the HUD camera's `DrawScene`). The reference
/// renders them before `Win3DDrawAll` draws the list, so `Render`'s
/// change of the target panel's mode marks the list dirty before this
/// frame's rebuild test; the port's render comes after this, so the change
/// is taken here ([`HudContactList::follow_panel_mode`], PT82). A list
/// `Win3DDrawAll` does not draw (hidden, or hidden by this frame's
/// `Render`) steps no timer and does not rebuild.
#[allow(clippy::too_many_arguments)]
pub fn prepare<S: rebuild::ContactSource>(
    ui: &mut Ui,
    window: NodeId,
    frame_time: f64,
    hud_renders: bool,
    player: (u32, Option<u32>),
    targets: rebuild::WaypointTargets,
    route_generation: Option<u32>,
    source: impl FnOnce() -> S,
) {
    let gate = ui
        .services
        .game_option(super::maneuvers::OPT_INTERFACE_GROUP)
        != 0
        && ui.services.game_option(super::maneuvers::OPT_HUD) != 0
        && ui.cursor_drawn
        && ui.services.player_ship()
        && !ui.services.letterbox_visible();
    let panel_mode = ui
        .find_by_name(super::target::NAME)
        .and_then(|t| ui.widget::<super::target::HudTarget>(t))
        .map_or(3, |t| t.get_mode(false));
    // `Win3DDrawAll` draws only a visible root window: the list draws when
    // this frame's `Render` shows it (the panel's mode 0 or 2) or, on a
    // frame without the HUD's render, when it is shown already.
    let shown = if hud_renders {
        panel_mode == 0 || panel_mode == 2
    } else {
        ui.node(window)
            .is_some_and(|n| n.parent().is_none() && n.flags & VISIBLE != 0)
    };
    let Some(list) = ui.widget_mut::<HudContactList>(window) else {
        return;
    };
    if hud_renders && list.follow_panel_mode(panel_mode) {
        list.panel_mode_taken = true;
    }
    (list.player_id, list.target_id) = player;
    list.drawn = gate && shown;
    if !list.drawn {
        return;
    }
    // `G_bHudContactListRefreshRequested`, which `BestPathObjectivesChanged`
    // raises and the draw takes once its gate passes (PT50): new objectives
    // rebuild the rows this frame, not on the three-second timer.
    if let Some(generation) = route_generation {
        if list.route_seen.is_some_and(|seen| seen != generation) {
            list.dirty = true;
        }
        list.route_seen = Some(generation);
    }
    // The waypoints' `AutoId`s the rows' names read, and what
    // `IsEntryTarget` reads.
    list.waypoint_ids = targets.waypoints.iter().map(|w| w.auto_id).collect();
    list.waypoint_targets = targets;
    list.name_refresh_timer = r(frame_time + f64::from(list.name_refresh_timer));
    let timer = frame_time + f64::from(list.rebuild_timer);
    list.rebuild_timer = r(timer);
    if timer >= f64::from(REBUILD_SECONDS) || list.dirty {
        let left = timer - f64::from(REBUILD_SECONDS);
        list.rebuild_timer = if left < 0.0 { 0.0 } else { r(left) };
        let src = source();
        if let Some(entries) = rebuild::rebuild(&src, list.filter_mode, panel_mode) {
            list.entries = entries;
        }
        list.dirty = false;
        list.rebuilt = true;
    }
}

/// `NnTextControl::SetNumberText`.
fn set_number_text(ui: &mut Ui, node: Option<NodeId>, text: &[u8]) {
    let Some(id) = node else { return };
    ui.with_widget(id, (), |w, ui| {
        if let Some(t) = w.as_any_mut().downcast_mut::<TextControlWidget>() {
            t.text.set_number_text(ui, id, text);
        }
    });
}

fn set_flags(ui: &mut Ui, node: Option<NodeId>, on: bool) {
    if let Some(n) = node.and_then(|n| ui.node_mut(n)) {
        n.flags = if on {
            n.flags | ACTIVE | VISIBLE
        } else {
            n.flags & !(ACTIVE | VISIBLE)
        };
    }
}

impl HudContactList {
    /// `Render`'s test of the target panel's mode `mode`: in mode 0 or 2,
    /// a mode other than the one last followed is followed and marks the
    /// list dirty. Whether it changed.
    fn follow_panel_mode(&mut self, mode: i32) -> bool {
        if (mode != 0 && mode != 2) || mode == self.last_panel_mode {
            return false;
        }
        self.last_panel_mode = mode;
        self.dirty = true;
        true
    }

    /// `Draw`'s rows: after a rebuild or a scroll the layout pass, else the
    /// refresh pass; then the rows' labels lent to their name texts for
    /// the children's draw (`SwapRowLabels` around `WinControl::Draw`).
    fn draw_rows(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost, rebuilt: bool) {
        let count = self.entries.len();
        let max_top = count.saturating_sub(ROWS);
        if self.scroll_pos as usize > max_top {
            self.scroll_pos = u32::try_from(max_top).unwrap_or(u32::MAX);
        }
        if self.last_scroll == i64::from(self.scroll_pos) && !rebuilt {
            self.refresh(ui);
        } else {
            self.layout(ui);
        }
        self.swap_row_labels(ui);
        ui.draw_children(id, host);
        self.swap_row_labels(ui);
    }

    /// `SwapRowLabels`: each row with a label swaps it with its name
    /// text's own string; the second call puts them back.
    fn swap_row_labels(&mut self, ui: &mut Ui) {
        for row in 0..ROWS {
            let (Some(object), Some(node)) = (self.row_labels[row], self.c.name_texts[row]) else {
                continue;
            };
            let Some(label) = self.labels.get_mut(&object) else {
                continue;
            };
            if let Some(t) = ui.widget_mut::<TextControlWidget>(node) {
                std::mem::swap(&mut t.text.text, &mut label.text);
            }
        }
    }

    /// The row's object's label, when it is still good
    /// (`GetFlag3IfSurfaceWidthUnchanged`).
    fn valid_label(&self, ui: &Ui, object: u32) -> bool {
        self.labels.get(&object).is_some_and(|l| l.valid(ui))
    }

    /// `IsEntryTarget(entry, player's target, filter mode not 4)`: an
    /// object's row its object the target; a waypoint's row the HUD
    /// waypoint on it, or (but in filter mode 4) its object the target.
    fn is_target(&self, entry: &rebuild::ContactEntry) -> bool {
        if self.looks.contains_key(&entry.id) && self.target_id == Some(entry.id) {
            return true;
        }
        self.waypoint_targets.is_entry_target(
            entry,
            self.target_id.unwrap_or(0),
            self.filter_mode != 4,
        )
    }

    /// The row's colour: violet for a waypoint, else the object's
    /// reputation colour; the target's amber, else pulsed under the
    /// cursor (`ContactCursorRay` on the icon, range or name, the pick not
    /// blocked); set on the three controls.
    fn colour_row(&self, ui: &mut Ui, row: usize, entry: &rebuild::ContactEntry, base: u32) {
        let c = self.c;
        let mut colour = base;
        if self.is_target(entry) {
            colour = palette::AMBER;
        } else {
            let ray =
                neuron_client::ui::widescreen::cursor_ray(&ui.camera, ui.cursor.0, ui.cursor.1);
            let hot = [c.icons[row], c.range_texts[row], c.name_texts[row]]
                .into_iter()
                .flatten()
                .any(|node| ui.with_widget(node, false, |w, ui| w.hit_test(ui, node, ray)));
            if hot && !mouse_pick_blocked(ui) {
                colour = ui.pulse.blend_from(colour);
            }
        }
        let rgba = colour.to_le_bytes();
        for node in [c.icons[row], c.range_texts[row], c.name_texts[row]]
            .into_iter()
            .flatten()
        {
            ui.property(node, Property::Colour(rgba, true));
        }
    }

    /// The row's icon mesh and montage tile, set when the mesh differs:
    /// the kind's, or the chat icon for an object the comm watches
    /// (`HudCommIsWatchedObjectId`).
    fn set_icon(&self, ui: &mut Ui, row: usize, kind: usize, object: Option<u32>) {
        let Some(icon) = self.c.icons[row] else {
            return;
        };
        let path = match object {
            Some(id) if crate::hud::comm::is_watched_object_id(self.comm_watched, id) => {
                CHAT_ICON_PATH
            }
            _ => ICON_PATHS[kind],
        };
        let mut current = Vec::new();
        ui.property(icon, Property::GetMeshPath(&mut current, 0x100));
        // `strcmp`: the buffer's string up to its terminator.
        if neuron_core::hash::c_str(&current) != path {
            ui.property(icon, Property::Mesh(path, b""));
            let tile = ui.montage_tile(path);
            if let Some(b) =
                ui.widget_mut::<neuron_client::ui::controls::button::ButtonWidget>(icon)
            {
                b.button.montage_tile = tile;
            }
        }
    }

    /// `Draw`'s refresh pass, the same rows as last time: each row's
    /// object lends its label when it is still good, the icon and the
    /// colour are set again. A gone object's row and a white ship no
    /// player flies without a faction mark the list dirty and give their
    /// row to the next.
    fn refresh(&mut self, ui: &mut Ui) {
        let mut row = 0;
        let entries = std::mem::take(&mut self.entries);
        for entry in entries.iter().skip(self.scroll_pos as usize) {
            let waypoint = entry.kind == 4 || entry.kind == 3;
            let look = self.looks.get(&entry.id).cloned();
            match &look {
                None if !waypoint => {
                    self.dirty = true;
                    continue;
                }
                Some(_) if self.valid_label(ui, entry.id) => {
                    self.row_labels[row] = Some(entry.id);
                }
                _ => {}
            }
            let kind = usize::try_from(entry.kind).unwrap_or(0).min(15);
            self.set_icon(ui, row, kind, look.as_ref().map(|_| entry.id));
            let colour = match &look {
                _ if waypoint => palette::ORANGE,
                Some(look) => {
                    let ship_npc = matches!(&look.name, label::NameSource::Ship(s) if !s.is_player);
                    if look.colour & 0xff_ffff == palette::WHITE & 0xff_ffff
                        && ship_npc
                        && look.unaffiliated_npc
                    {
                        self.dirty = true;
                        continue;
                    }
                    look.colour
                }
                None => palette::WHITE,
            };
            self.colour_row(ui, row, entry, colour);
            row += 1;
            if row >= ROWS {
                break;
            }
        }
        self.entries = entries;
    }

    /// `Draw`'s layout pass, after a rebuild or a scroll: each row from
    /// the first visible one shown with its range and name, its name
    /// text's font, offset and (without a label) text, its icon, colour
    /// and tool tip; the rows past the end hidden; the scroll bar's range.
    /// A row's name ([`label::row_name`]) is its object's label when that
    /// is still good (a trade lane's is made again every 30 seconds);
    /// the rows the naming leaves out give their place to the next.
    fn layout(&mut self, ui: &mut Ui) {
        let count = self.entries.len();
        self.last_scroll = i64::from(self.scroll_pos);
        let mut refresh_names = false;
        if self.name_refresh_timer > NAME_REFRESH_SECONDS {
            self.name_refresh_timer = 0.0;
            refresh_names = true;
        }
        let c = self.c;
        let mut row = 0;
        let entries = std::mem::take(&mut self.entries);
        for entry in entries.iter().skip(self.scroll_pos as usize) {
            set_flags(ui, c.icons[row], true);
            set_flags(ui, c.range_texts[row], true);
            set_flags(ui, c.name_texts[row], true);
            let waypoint = entry.kind == 4 || entry.kind == 3;
            let look = self.looks.get(&entry.id).cloned();
            if look.is_none() && !waypoint {
                self.dirty = true;
                continue;
            }
            match rebuild::range_text(entry.distance) {
                Some(text) => set_number_text(ui, c.range_texts[row], text.as_bytes()),
                None => {
                    if let Some(t) = c.range_texts[row] {
                        ui.property(t, Property::Other(0x1e, 0x3ce, 0));
                    }
                }
            }
            let name = if look.is_some()
                && self.valid_label(ui, entry.id)
                && !(refresh_names && entry.kind == 7)
            {
                // The object's label is still good.
                self.row_labels[row] = Some(entry.id);
                None
            } else {
                Some(label::row_name(
                    entry,
                    look.as_ref(),
                    self.player_id,
                    &self.own_name,
                    self.system,
                    &self.waypoint_ids,
                    &mut crate::hud::caption::UiText(ui),
                ))
            };
            let mut text = None;
            match name {
                Some(label::RowName::Skip) => continue,
                Some(label::RowName::Label {
                    text: name,
                    player_font,
                }) => {
                    let font = if player_font {
                        self.fonts.1
                    } else {
                        self.fonts.0
                    };
                    let mut object_label = self.labels.remove(&entry.id).unwrap_or_default();
                    label::apply_row_label(ui, &mut object_label, font, &name);
                    self.labels.insert(entry.id, object_label);
                    self.row_labels[row] = Some(entry.id);
                }
                Some(label::RowName::Text(name)) => text = Some(name),
                None => {}
            }
            if let Some(name) = c.name_texts[row] {
                let labelled = self.row_labels[row].is_some();
                let other_player = entry.kind == 0xe || entry.kind == 0xf;
                if !labelled {
                    let font: &[u8] = if other_player {
                        b"PlayerName"
                    } else {
                        b"HudSmall"
                    };
                    ui.with_widget(name, (), |w, ui| {
                        if let Some(t) = w.as_any_mut().downcast_mut::<TextControlWidget>() {
                            t.text.set_font_by_name(ui, font);
                        }
                    });
                }
                let home = ui.win_control(name).map_or(Vector::ZERO, |w| w.home_offset);
                let mut offset = home;
                if other_player {
                    offset.y = r(f64::from(offset.y) - GROUP_NAME_DROP);
                }
                ui.property(name, Property::Offset(offset));
                if !labelled {
                    let text = text.unwrap_or_default();
                    ui.property(name, Property::SetText(Some(&text)));
                }
            }
            let kind = usize::try_from(entry.kind).unwrap_or(0).min(15);
            self.set_icon(ui, row, kind, look.as_ref().map(|_| entry.id));
            let colour = match &look {
                _ if waypoint => palette::ORANGE,
                Some(look) => look.colour,
                None => palette::WHITE,
            };
            self.colour_row(ui, row, entry, colour);
            if let Some(icon) = c.icons[row] {
                ui.property(icon, Property::ToolTip(TOOLTIP_IDS[kind]));
            }
            row += 1;
            if row >= ROWS {
                break;
            }
        }
        self.entries = entries;
        for hidden in row..ROWS {
            set_flags(ui, c.range_texts[hidden], false);
            set_flags(ui, c.name_texts[hidden], false);
            set_flags(ui, c.icons[hidden], false);
        }
        if let Some(scroll) = c.scroll {
            let last = i32::try_from(count).unwrap_or(i32::MAX) - 1;
            ui.property(scroll, Property::ScrollRange(0, last));
        }
    }
}

/// Hands the list what its draw reads this frame: the rows' objects'
/// looks ([`source::read_looks`]) and the player's system for a ring's
/// location line.
pub fn set_looks(
    ui: &mut Ui,
    window: NodeId,
    looks: BTreeMap<u32, label::RowLook>,
    system: Option<crate::hud::caption::CaptionSystem>,
    own_name: &[u16],
) {
    if let Some(list) = ui.widget_mut::<HudContactList>(window) {
        list.looks = looks;
        list.system = system;
        if list.own_name != own_name {
            list.own_name = own_name.to_vec();
        }
    }
}

/// The labels of the client objects that are gone (`alive` answers
/// false) given back, as the objects' destruction frees theirs.
pub fn prune_labels(ui: &mut Ui, window: NodeId, alive: impl Fn(u32) -> bool) {
    let Some(list) = ui.widget_mut::<HudContactList>(window) else {
        return;
    };
    let mut labels = std::mem::take(&mut list.labels);
    labels.retain(|&id, label| {
        let keep = alive(id);
        if !keep {
            label.text.clear_contents(ui);
        }
        keep
    });
    if let Some(list) = ui.widget_mut::<HudContactList>(window) {
        list.labels = labels;
    }
}

/// The rows' object ids, when the list draws this frame (what
/// [`source::read_looks`] reads).
#[must_use]
pub fn drawn_ids(ui: &Ui, window: NodeId) -> Option<Vec<u32>> {
    let list = ui.widget::<HudContactList>(window)?;
    list.drawn
        .then(|| list.entries.iter().map(|e| e.id).collect())
}

/// `HudIsMousePickBlocked` (`hud_target.cpp:413-438`): blocked while a
/// NeuroNet screen is up, without the cursor, while the server's tick is
/// held (`IsClientServerTickPaused`, on a remote server too, whose tick
/// goes on) and while the location is in transition; not blocked when
/// docked; otherwise blocked without the player's ship.
pub fn mouse_pick_blocked(ui: &mut Ui) -> bool {
    if ui.services.nn_screen_up()
        || !ui.cursor_drawn
        || ui.services.server_tick_paused()
        || ui.services.location_in_transition()
    {
        return true;
    }
    if ui.services.docked() {
        return false;
    }
    !ui.services.player_ship()
}

/// The element (`HUD_ContactList`'s `HUDItem` face).
#[derive(Debug)]
pub struct HudContactListItem {
    pub window: NodeId,
}

impl HudItem for HudContactListItem {
    fn name(&self) -> &[u8] {
        SECTION
    }
    fn type_name(&self) -> &'static str {
        "class HUD_ContactList"
    }
    fn window(&self) -> Option<NodeId> {
        Some(self.window)
    }
    /// `HUD_ContactList::Render`: the list shown while the target panel's
    /// mode (`GetMode(false)`) is 0 or 2, else hidden; on a change of mode
    /// the list marked dirty and, for the formation list (2), the filter
    /// buttons hidden and the title shown, else the other way round. The
    /// flags are set directly, without the children's walk.
    fn render(&mut self, ui: &mut Ui, cx: &super::RenderCx) {
        let id = self.window;
        let mode = cx
            .target_panel
            .and_then(|t| ui.widget::<super::target::HudTarget>(t))
            .map_or(3, |t| t.get_mode(false));
        let set = |ui: &mut Ui, node: Option<NodeId>, on: bool| {
            if let Some(n) = node.and_then(|n| ui.node_mut(n)) {
                n.flags = if on {
                    n.flags | ACTIVE | VISIBLE
                } else {
                    n.flags & !(ACTIVE | VISIBLE)
                };
            }
        };
        let Some(list) = ui.widget_mut::<HudContactList>(id) else {
            return;
        };
        if mode != 0 && mode != 2 {
            list.last_panel_mode = -1;
            list.panel_mode_taken = false;
            set(ui, Some(id), false);
            return;
        }
        let changed = list.follow_panel_mode(mode) | std::mem::take(&mut list.panel_mode_taken);
        let (filters, title) = (list.c.filters, list.c.formation_title);
        set(ui, Some(id), true);
        if !changed {
            return;
        }
        let formation = mode == 2;
        // The reference's order: important, ships, solar, then all and
        // loot for the formation list, loot and all otherwise; the flags
        // are independent.
        for filter in filters {
            set(ui, filter, !formation);
        }
        set(ui, title, formation);
    }
}

/// `HUDFACTORY<HUD_ContactList>::Create`: the constructor, which makes the
/// window (`Create(0, 0)`), names it "HUD_ContactList" and sets the list's
/// state. The player ship's scanner and the two fonts it looks up are the
/// draw's.
pub fn create(_reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let id = ui.alloc(Some(Box::new(HudContactList::default())));
    ui.with_widget(id, false, |w, ui| {
        w.create(ui, id, None, &mut Payload::None)
    });
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(NAME));
        n.class_name = Some("HUD_ContactList");
        // A wide surface's left edge (`CornerShare`, `hud_widescreen.cpp`).
        n.anchor = Anchor::Edge(-1.0);
    }
    if let Some(list) = ui.widget_mut::<HudContactList>(id) {
        list.scroll_pos = 0;
        list.rebuild_timer = REBUILD_SECONDS;
        list.filter_mode = 0;
        list.dirty = false;
        list.last_panel_mode = -1;
        list.name_refresh_timer = 0.0;
        list.last_scroll = -1;
    }
    let find = |name: &[u8]| ui.fonts.as_ref().and_then(|f| f.find_font(name));
    let fonts = (find(b"HudSmall"), find(b"PlayerName"));
    if let Some(list) = ui.widget_mut::<HudContactList>(id) {
        list.fonts = fonts;
    }
    Some(Box::new(HudContactListItem { window: id }))
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::widescreen::Surface;

    use super::*;

    /// `OnEvent`'s step from a waypoint's row: the row is the target's by
    /// `IsEntryTarget` (the HUD waypoint on it, or its object the target),
    /// so the next and previous commands step from it, over the player's
    /// own row; with no listed target the first row is selected.
    /// D2003: the waypoints the draw reads (the rows' names and
    /// `IsEntryTarget`) are taken each frame, between the rebuilds.
    #[test]
    fn the_waypoints_are_read_each_frame_between_rebuilds() {
        use rebuild::{NavWaypoint, WaypointTargets};
        struct InFlight;
        impl neuron_client::ui::services::UiServices for InFlight {
            fn player_ship(&mut self) -> bool {
                true
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(InFlight);
        ui.cursor_drawn = true;
        let mut reader = IniReader::new();
        let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
        {
            let list = ui.widget_mut::<HudContactList>(id).unwrap();
            list.rebuild_timer = 0.0;
            list.dirty = false;
        }
        let targets = |auto_id: i32, at: f32| WaypointTargets {
            waypoints: vec![NavWaypoint {
                pos: Vector::new(at, 0.0, 0.0),
                auto_id,
                ..NavWaypoint::default()
            }],
            best_path_first: None,
            hud_waypoint: Some(Vector::new(at, 0.0, 0.0)),
        };
        for (auto_id, at) in [(1, 10.0), (2, 500.0)] {
            prepare(
                &mut ui,
                id,
                1.0 / 30.0,
                false,
                (7, None),
                targets(auto_id, at),
                Some(4),
                || -> source::WorldContacts { unreachable!("no rebuild within three seconds") },
            );
            let list = ui.widget::<HudContactList>(id).unwrap();
            assert!(!list.rebuilt);
            assert_eq!(list.waypoint_ids, [auto_id]);
            assert_eq!(list.waypoint_targets, targets(auto_id, at));
        }
        // PT50: new objectives (`BestPathObjectivesChanged`) rebuild the rows
        // on the next frame the list draws, not on the three-second timer.
        prepare(
            &mut ui,
            id,
            1.0 / 30.0,
            false,
            (7, None),
            targets(1, 10.0),
            Some(5),
            source::WorldContacts::default,
        );
        let list = ui.widget::<HudContactList>(id).unwrap();
        assert!(list.rebuilt);
        assert!(!list.dirty);
        assert_eq!(list.route_seen, Some(5));
    }

    #[test]
    fn the_target_step_starts_from_a_waypoint_row() {
        use rebuild::{ContactEntry, ContactObject, NavWaypoint, WaypointTargets};
        let object = |id: u32| ContactEntry {
            kind: 1,
            object: Some(ContactObject {
                id,
                ..ContactObject::default()
            }),
            id,
            ..ContactEntry::default()
        };
        let waypoint = ContactEntry {
            kind: 4,
            index: 0,
            ..ContactEntry::default()
        };
        let mut list = HudContactList {
            entries: vec![object(5), waypoint, object(7), object(8)],
            player_id: 7,
            target_id: Some(99),
            waypoint_targets: WaypointTargets {
                waypoints: vec![NavWaypoint {
                    pos: Vector::new(100.0, 0.0, 50.0),
                    object_id: 0,
                    ..NavWaypoint::default()
                }],
                best_path_first: None,
                hud_waypoint: Some(Vector::new(100.0, 0.0, 50.0)),
            },
            ..HudContactList::default()
        };
        let gates = super::super::EventGates {
            player_ship: true,
            ..super::super::EventGates::default()
        };
        // Next: past the player's row (7) to 8.
        assert!(list.on_event(0x1d, gates));
        assert_eq!(list.pending_select.take(), Some(8));
        // Previous: 5.
        assert!(list.on_event(0x1e, gates));
        assert_eq!(list.pending_select.take(), Some(5));
        assert!(list.pending_waypoints.is_empty());
        // The waypoint's object the target, the HUD waypoint elsewhere.
        list.waypoint_targets.waypoints[0].object_id = 99;
        list.waypoint_targets.hud_waypoint = None;
        assert!(list.on_event(0x1d, gates));
        assert_eq!(list.pending_select.take(), Some(8));
        // Not listed: the first row.
        list.waypoint_targets.waypoints[0].object_id = 0;
        assert!(list.on_event(0x1e, gates));
        assert_eq!(list.pending_select.take(), Some(5));
    }

    /// `HudIsMousePickBlocked`'s order: the NeuroNet screen, the cursor,
    /// the paused tick and the transition block; docked does not; else the
    /// player's ship decides.
    #[test]
    fn the_pick_is_blocked_in_the_references_order() {
        #[derive(Clone, Copy, Default)]
        struct State {
            screen: bool,
            paused: bool,
            transition: bool,
            docked: bool,
            ship: bool,
        }
        struct Services(State);
        impl neuron_client::ui::services::UiServices for Services {
            fn nn_screen_up(&mut self) -> bool {
                self.0.screen
            }
            fn server_tick_paused(&mut self) -> bool {
                self.0.paused
            }
            fn location_in_transition(&mut self) -> bool {
                self.0.transition
            }
            fn docked(&mut self) -> bool {
                self.0.docked
            }
            fn player_ship(&mut self) -> bool {
                self.0.ship
            }
        }
        let blocked = |cursor: bool, state: State| {
            let mut ui = Ui::new(Surface::new(1024, 768));
            ui.cursor_drawn = cursor;
            ui.services = Box::new(Services(state));
            mouse_pick_blocked(&mut ui)
        };
        let flying = State {
            ship: true,
            ..State::default()
        };
        assert!(!blocked(true, flying));
        assert!(blocked(false, flying), "no cursor");
        for state in [
            State {
                screen: true,
                ..flying
            },
            State {
                paused: true,
                ..flying
            },
            State {
                transition: true,
                ..flying
            },
            State {
                screen: true,
                docked: true,
                ..flying
            },
        ] {
            assert!(blocked(true, state));
        }
        let docked = State {
            docked: true,
            ..State::default()
        };
        assert!(!blocked(true, docked), "docked without a ship");
        assert!(blocked(true, State::default()), "in space without a ship");
    }

    #[test]
    fn the_window_is_shown_with_every_child_hidden() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut reader = IniReader::new();
        let item = create(&mut reader, &mut ui).expect("the element");
        assert_eq!(item.name(), b"ContactList");
        let id = item.window().unwrap();
        let node = ui.node(id).unwrap();
        assert_eq!(node.name(), b"HUD_ContactList");
        assert_eq!(node.flags & (ACTIVE | VISIBLE), ACTIVE | VISIBLE);
        let children = ui.children(id);
        assert_eq!(children.len(), 1 + 2 * ROWS + ROWS + 5 + 1);
        for child in children {
            assert_eq!(ui.node(child).unwrap().flags & (ACTIVE | VISIBLE), 0);
        }
        let list = ui.widget_mut::<HudContactList>(id).unwrap();
        assert_eq!(list.last_panel_mode, -1);
        assert_eq!(list.rebuild_timer, 3.0);
        let names: Vec<Vec<u8>> = ui
            .children(id)
            .iter()
            .map(|&c| ui.node(c).unwrap().name().to_vec())
            .collect();
        assert_eq!(names[0], b"FormationTitle");
        assert_eq!(names[1], b"ContactListRangeText0");
        assert_eq!(names[2], b"ContactListNameText0");
        assert_eq!(names[17], b"ContactListIcon0");
        assert_eq!(names[25], b"ImportantFilterButton");
        assert_eq!(names[30], b"ContactListScroll");
    }

    #[test]
    fn the_rows_step_down_from_the_top() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut reader = IniReader::new();
        let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
        let c = ui.widget_mut::<HudContactList>(id).unwrap().c;
        let offset = |ui: &Ui, n: Option<NodeId>| ui.win_control(n.unwrap()).unwrap().offset;
        // The dump's bits: 0x3bb4395b, 0xbc4cccca; 0x3c54fdf5; 0x3a831270.
        assert_eq!(offset(&ui, c.range_texts[0]).y.to_bits(), 0x3bb4_395b);
        assert_eq!(offset(&ui, c.range_texts[1]).y.to_bits(), 0xbc4c_ccca);
        assert_eq!(offset(&ui, c.name_texts[0]).y.to_bits(), 0x3c54_fdf5);
        assert_eq!(offset(&ui, c.icons[0]).y.to_bits(), 0x3a83_1270);
        assert_eq!(offset(&ui, c.icons[7]).y.to_bits(), 0xbdff_ffff);
    }

    #[test]
    fn a_rows_click_selects_its_contact_and_a_double_click_opens_the_target() {
        struct InFlight;
        impl neuron_client::ui::services::UiServices for InFlight {
            fn player_ship(&mut self) -> bool {
                true
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(InFlight);
        ui.cursor_drawn = true;
        let mut reader = IniReader::new();
        let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
        let panel = ui.alloc(Some(Box::new(crate::hud::target::HudTarget::default())));
        ui.node_mut(panel)
            .unwrap()
            .set_name(Some(crate::hud::target::NAME));
        ui.register(panel);
        let c = {
            let list = ui.widget_mut::<HudContactList>(id).unwrap();
            list.entries = (0..10_u32)
                .map(|i| rebuild::ContactEntry {
                    id: 100 + i,
                    ..rebuild::ContactEntry::default()
                })
                .collect();
            list.scroll_pos = 2;
            list.c
        };
        let click = |ui: &mut Ui, msg: i32, from: Option<NodeId>| {
            ui.property(
                id,
                Property::FromChild {
                    msg,
                    from: from.unwrap(),
                    value: 0,
                },
            )
        };
        // The second row's name: the fourth contact (the scroll is 2).
        assert_eq!(click(&mut ui, 0x26, c.name_texts[1]), 1);
        let pending = |ui: &mut Ui| {
            ui.widget_mut::<HudContactList>(id)
                .unwrap()
                .pending_select
                .take()
        };
        assert_eq!(pending(&mut ui), Some(103));
        // A double click on the first row's icon: the third contact, and
        // the target panel in the target view.
        assert_eq!(click(&mut ui, 0x27, c.icons[0]), 1);
        assert_eq!(pending(&mut ui), Some(102));
        assert_eq!(
            ui.widget::<crate::hud::target::HudTarget>(panel)
                .unwrap()
                .mode,
            1
        );
        // Anything else is not taken.
        assert_eq!(click(&mut ui, 0x27, c.scroll), 0);
    }

    /// PT208: the scroll bar's arrow held down takes the list along, a row a
    /// frame, to its last page.
    #[test]
    fn a_held_scroll_arrow_takes_the_list_along() {
        use neuron_client::ui::controls::scroll::UiScroll;
        struct InFlight;
        impl neuron_client::ui::services::UiServices for InFlight {
            fn player_ship(&mut self) -> bool {
                true
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(InFlight);
        ui.cursor_drawn = true;
        ui.frame_time = 1.0 / 30.0;
        let mut reader = IniReader::new();
        let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
        let entry = |i: u32| rebuild::ContactEntry {
            id: 100 + i,
            kind: 4,
            ..rebuild::ContactEntry::default()
        };
        let list = ui.widget_mut::<HudContactList>(id).unwrap();
        list.entries = (0..30).map(entry).collect();
        let bar = list.c.scroll.unwrap();
        let mut host = neuron_client::ui::tree::QuadHost::default();
        let mut draw = |ui: &mut Ui| {
            ui.widget_mut::<HudContactList>(id).unwrap().drawn = true;
            ui.draw_all(&mut host);
            ui.widget::<HudContactList>(id).unwrap().scroll_pos
        };
        // The layout gives the bar its range.
        assert_eq!(draw(&mut ui), 0);
        let hold = ui.widget_mut::<UiScroll>(bar).unwrap();
        (hold.drag_part, hold.repeat_timer) = (1, -0.1);
        let first_rows: Vec<u32> = (0..25).map(|_| draw(&mut ui)).collect();
        assert_eq!(first_rows[..4], [1, 2, 3, 4]);
        assert_eq!(first_rows[24], 22, "{first_rows:?}");
    }

    /// PT221: on a wide surface the list lies at the left edge, and the
    /// thumb of its scroll bar is picked up there and drags the list as on a
    /// 4:3 one.
    #[test]
    fn a_wide_surface_drags_the_scroll_bar_at_its_edge() {
        use neuron_client::ui::controls::scroll::UiScroll;
        use neuron_client::ui::message::Input;
        struct InFlight;
        impl neuron_client::ui::services::UiServices for InFlight {
            fn player_ship(&mut self) -> bool {
                true
            }
        }
        // The first shown row after each step of a drag down the bar, and
        // the column it was made in.
        let dragged = |width: i32| {
            let mut ui = Ui::new(Surface::new(width, 768));
            ui.services = Box::new(InFlight);
            ui.cursor_drawn = true;
            ui.frame_time = 1.0 / 30.0;
            let id = create(&mut IniReader::new(), &mut ui)
                .and_then(|i| i.window())
                .unwrap();
            let list = ui.widget_mut::<HudContactList>(id).unwrap();
            list.entries = (0..30)
                .map(|i| rebuild::ContactEntry {
                    id: 100 + i,
                    kind: 4,
                    ..rebuild::ContactEntry::default()
                })
                .collect();
            let bar = list.c.scroll.unwrap();
            let mut host = neuron_client::ui::tree::QuadHost::default();
            let mut frame = |ui: &mut Ui| {
                ui.widget_mut::<HudContactList>(id).unwrap().drawn = true;
                ui.update_all(1.0 / 30.0);
                ui.draw_all(&mut host);
                ui.widget::<HudContactList>(id).unwrap().scroll_pos
            };
            frame(&mut ui);
            let thumb = ui.widget::<UiScroll>(bar).unwrap().thumb;
            let at = ui.node(bar).unwrap().position;
            let middle = Vector::new(
                at.x + (thumb.x0 + thumb.x1) / 2.0,
                at.y + (thumb.y0 + thumb.y1) / 2.0,
                at.z,
            );
            let shift = ui.shift_pixels_for(bar);
            let (x, y, _) = ui
                .with_shift(shift, |ui| ui.camera.project(middle))
                .expect("on the screen");
            let (x, y) = (x.round() as i32, y.round() as i32);
            let mut rows = Vec::new();
            for step in 0..6 {
                ui.cursor = (x, y + 4 * step);
                let _ = ui.handle(Input::Move { x, y: y + 4 * step });
                if step == 0 {
                    assert_eq!(ui.hover(), Some(bar));
                    let _ = ui.handle(Input::Button(MouseButton::LEFT_DOWN));
                }
                rows.push(frame(&mut ui));
            }
            (x, rows)
        };
        let (x, rows) = dragged(1024);
        assert!(rows[5] > rows[0], "{rows:?}");
        for width in [1228, 1366, 1792] {
            let (wide_x, wide_rows) = dragged(width);
            // The same distance from the left edge.
            assert!((x - wide_x).abs() <= 1, "{width}: {x} and {wide_x}");
            assert_eq!(rows, wide_rows, "{width}");
        }
    }

    /// PT82: the reference renders the HUD's elements (`HudElementListRender`)
    /// before `Win3DDrawAll` draws the list, so on the first frame the list
    /// draws, `Render`'s change of the target panel's mode joins the
    /// timer's rebuild: one rebuild, and one `GetCachedAttitude` call per
    /// listed ship, not a second one on the next frame. While `Render`
    /// hides the list (the panel's mode reads 3 while it is collapsed or
    /// sliding) `Win3DDrawAll` does not draw it: no timer steps and no
    /// rebuild comes.
    #[test]
    fn a_change_of_the_panels_mode_joins_the_frames_rebuild() {
        struct InFlight;
        impl neuron_client::ui::services::UiServices for InFlight {
            fn player_ship(&mut self) -> bool {
                true
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(InFlight);
        ui.cursor_drawn = true;
        let mut reader = IniReader::new();
        let mut item = create(&mut reader, &mut ui).expect("an element");
        let id = item.window().unwrap();
        let filters = ui.widget::<HudContactList>(id).unwrap().c.filters;
        let panel = ui.alloc(Some(Box::new(crate::hud::target::HudTarget::default())));
        ui.node_mut(panel)
            .unwrap()
            .set_name(Some(crate::hud::target::NAME));
        ui.register(panel);
        let cx = crate::hud::RenderCx {
            dt: 0.0,
            target_panel: Some(panel),
            targeting: None,
            steer: Default::default(),
        };
        let mut rebuilds = 0;
        let frame = |ui: &mut Ui, item: &mut Box<dyn HudItem>, rebuilds: &mut u32| {
            prepare(
                ui,
                id,
                1.0 / 30.0,
                true,
                (7, None),
                rebuild::WaypointTargets::default(),
                None,
                || {
                    *rebuilds += 1;
                    source::WorldContacts::default()
                },
            );
            item.render(ui, &cx);
        };
        // The panel collapsed: its mode reads 3, the list is hidden.
        for _ in 0..5 {
            frame(&mut ui, &mut item, &mut rebuilds);
        }
        assert_eq!(rebuilds, 0);
        assert_eq!(ui.widget::<HudContactList>(id).unwrap().rebuild_timer, 3.0);
        assert!(!ui.node(id).unwrap().is(VISIBLE));
        ui.widget_mut::<crate::hud::target::HudTarget>(panel)
            .unwrap()
            .expanded = true;
        for _ in 0..2 {
            frame(&mut ui, &mut item, &mut rebuilds);
        }
        assert_eq!(rebuilds, 1);
        let list = ui.widget::<HudContactList>(id).unwrap();
        assert_eq!(list.last_panel_mode, 0);
        assert!(!list.dirty);
        assert!(!list.panel_mode_taken);
        // `Render` still showed the filter buttons for the change.
        assert!(
            filters
                .iter()
                .all(|&f| ui.node(f.unwrap()).unwrap().is(ACTIVE | VISIBLE))
        );
    }

    #[test]
    fn render_follows_the_target_panels_mode() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut reader = IniReader::new();
        let mut item = create(&mut reader, &mut ui).expect("an element");
        let id = item.window().unwrap();
        let filters = ui.widget::<HudContactList>(id).unwrap().c.filters;
        let title = ui.widget::<HudContactList>(id).unwrap().c.formation_title;
        let shown = |ui: &Ui, n: Option<NodeId>| ui.node(n.unwrap()).unwrap().is(ACTIVE | VISIBLE);
        // Without a target panel the mode reads 3: the list hides.
        item.render(&mut ui, &crate::hud::RenderCx::default());
        assert!(!ui.node(id).unwrap().is(VISIBLE));
        assert_eq!(ui.widget::<HudContactList>(id).unwrap().last_panel_mode, -1);
        // A panel in mode 0: the filter buttons shown, the title hidden,
        // the list dirty.
        let panel = ui.alloc(Some(Box::new(crate::hud::target::HudTarget {
            expanded: true,
            ..crate::hud::target::HudTarget::default()
        })));
        let cx = crate::hud::RenderCx {
            dt: 0.0,
            target_panel: Some(panel),
            targeting: None,
            steer: Default::default(),
        };
        item.render(&mut ui, &cx);
        assert!(ui.node(id).unwrap().is(ACTIVE | VISIBLE));
        assert!(filters.iter().all(|&f| shown(&ui, f)));
        assert!(!shown(&ui, title));
        let list = ui.widget::<HudContactList>(id).unwrap();
        assert!(list.dirty);
        assert_eq!(list.last_panel_mode, 0);
        // The formation list (2): the other way round.
        ui.widget_mut::<crate::hud::target::HudTarget>(panel)
            .unwrap()
            .set_mode(2);
        item.render(&mut ui, &cx);
        assert!(filters.iter().all(|&f| !shown(&ui, f)));
        assert!(shown(&ui, title));
    }

    /// A list in flight with `entries` and `looks`, drawn once after a
    /// rebuild, with the player's target `target`.
    fn drawn_list(
        entries: Vec<rebuild::ContactEntry>,
        looks: BTreeMap<u32, label::RowLook>,
        target: Option<u32>,
        hover: Option<usize>,
    ) -> (Ui, NodeId) {
        use neuron_core::catalog::{TextCatalog, TextCatalogs};
        struct InFlight;
        impl neuron_client::ui::services::UiServices for InFlight {
            fn player_ship(&mut self) -> bool {
                true
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(InFlight);
        ui.cursor_drawn = true;
        let mut catalog = TextCatalog::new();
        for (ids, text) in [
            (0x4a2_u16, "Unknown Station"),
            (10, "Police"),
            (50, "Defender"),
            (60, "Newark Station"),
        ] {
            catalog
                .add_string(ids, text.encode_utf16().collect())
                .unwrap();
        }
        let mut catalogs = TextCatalogs::new();
        catalogs.register(Some(catalog));
        ui.catalogs = Some(std::rc::Rc::new(catalogs));
        let mut reader = IniReader::new();
        let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
        {
            let list = ui.widget_mut::<HudContactList>(id).unwrap();
            list.entries = entries;
            list.target_id = target;
            list.player_id = 1;
            list.drawn = true;
            list.rebuilt = true;
        }
        set_looks(&mut ui, id, looks, None, &[]);
        let mut host = neuron_client::ui::tree::QuadHost::default();
        ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut host));
        if let Some(row) = hover {
            // The cursor on the row's icon, then the refresh pass.
            let icon = ui.widget::<HudContactList>(id).unwrap().c.icons[row].unwrap();
            let at = ui.node(icon).unwrap().position;
            let (x, y, _) = ui.camera.project(at).expect("on screen");
            #[allow(clippy::cast_possible_truncation)]
            {
                ui.cursor = (x.round() as i32, y.round() as i32);
            }
            ui.widget_mut::<HudContactList>(id).unwrap().drawn = true;
            ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut host));
        }
        (ui, id)
    }

    fn entry(kind: i32, id: u32) -> rebuild::ContactEntry {
        rebuild::ContactEntry {
            kind,
            object: Some(rebuild::ContactObject::default()),
            id,
            ..rebuild::ContactEntry::default()
        }
    }

    fn npc(colour: u32, short_name: u32) -> label::RowLook {
        label::RowLook {
            colour,
            name: label::NameSource::Ship(label::ShipName {
                short_name,
                ids_name: 50,
                type_bits: 0x1_0000,
                ..label::ShipName::default()
            }),
            ..label::RowLook::default()
        }
    }

    fn solar(unvisited: bool) -> label::RowLook {
        label::RowLook {
            colour: palette::GREEN,
            name: label::NameSource::Simple(label::SimpleName {
                type_bits: 0x4,
                unvisited,
                ids_name: 60,
                caption: None,
            }),
            ..label::RowLook::default()
        }
    }

    fn name_text(ui: &Ui, id: NodeId, row: usize) -> (Option<String>, [u8; 4]) {
        let node = ui.widget::<HudContactList>(id).unwrap().c.name_texts[row].unwrap();
        let t = &ui.widget::<TextControlWidget>(node).unwrap().text;
        (
            t.text.text().map(String::from_utf16_lossy),
            t.override_colour,
        )
    }

    fn label_text(ui: &Ui, id: NodeId, object: u32) -> Option<String> {
        let list = ui.widget::<HudContactList>(id).unwrap();
        list.labels
            .get(&object)
            .and_then(|l| l.text.text().map(String::from_utf16_lossy))
    }

    #[test]
    fn the_rows_are_labelled_by_their_names_and_coloured_by_reputation() {
        let entries = vec![
            entry(5, 10),
            // An unnamed fighter (no pilot, no short name shown): left
            // out, the next object takes its row.
            entry(0, 11),
            entry(2, 12),
            entry(2, 13),
            entry(5, 14),
        ];
        let mut looks = BTreeMap::new();
        looks.insert(10, npc(palette::RED, 10));
        looks.insert(11, npc(palette::WHITE, 0));
        looks.insert(12, solar(false));
        looks.insert(13, solar(true));
        // 14 is gone: the list is dirty and its row stays empty.
        let (ui, id) = drawn_list(entries, looks, Some(12), None);
        let list = ui.widget::<HudContactList>(id).unwrap();
        assert!(list.dirty);
        // The rows lent their objects' labels (kept until the next draw).
        assert_eq!(list.row_labels[..3], [Some(10), Some(12), None]);
        // The labels hold the names; the labelled rows' name texts keep no
        // text after the draw, as the reference's.
        assert_eq!(
            label_text(&ui, id, 10).as_deref(),
            Some("Police - Defender")
        );
        assert_eq!(label_text(&ui, id, 12).as_deref(), Some("Newark Station"));
        assert_eq!(label_text(&ui, id, 11), None);
        assert_eq!(name_text(&ui, id, 0), (None, palette::RED.to_le_bytes()));
        // The target's row is amber.
        assert_eq!(name_text(&ui, id, 1), (None, palette::AMBER.to_le_bytes()));
        // An unvisited solar's type is its name text's own.
        assert_eq!(
            name_text(&ui, id, 2),
            (Some("Unknown Station".into()), palette::GREEN.to_le_bytes())
        );
        let shown = |row: usize| {
            let n = list.c.name_texts[row].unwrap();
            ui.node(n).unwrap().is(ACTIVE | VISIBLE)
        };
        assert!(shown(2));
        assert!(!shown(3), "the rows past the end hidden");
    }

    #[test]
    fn the_row_of_an_object_the_comm_watches_shows_the_chat_icon() {
        let entries = vec![entry(5, 10), entry(5, 11)];
        let mut looks = BTreeMap::new();
        looks.insert(10, npc(palette::RED, 10));
        looks.insert(11, npc(palette::GREEN, 10));
        let (mut ui, id) = drawn_list(entries, looks, None, None);
        let icon_path = |ui: &mut Ui, row: usize| {
            let icon = ui.widget::<HudContactList>(id).unwrap().c.icons[row].unwrap();
            let mut path = Vec::new();
            ui.property(icon, Property::GetMeshPath(&mut path, 0x100));
            neuron_core::hash::c_str(&path).to_vec()
        };
        assert_eq!(icon_path(&mut ui, 1), ICON_PATHS[5]);
        // Object 11 speaks: the refresh pass swaps its row's icon.
        {
            let list = ui.widget_mut::<HudContactList>(id).unwrap();
            list.comm_watched = [11, 0];
            list.drawn = true;
        }
        let mut host = neuron_client::ui::tree::QuadHost::default();
        ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut host));
        assert_eq!(icon_path(&mut ui, 0), ICON_PATHS[5]);
        assert_eq!(icon_path(&mut ui, 1), CHAT_ICON_PATH);
        // It stops: the kind's icon again.
        {
            let list = ui.widget_mut::<HudContactList>(id).unwrap();
            list.comm_watched = [0, 0];
            list.drawn = true;
        }
        ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut host));
        assert_eq!(icon_path(&mut ui, 1), ICON_PATHS[5]);
    }

    #[test]
    fn the_refresh_pass_lends_the_labels_and_pulses_the_hovered_row() {
        let entries = vec![entry(5, 10), entry(5, 11)];
        let mut looks = BTreeMap::new();
        looks.insert(10, npc(palette::RED, 10));
        looks.insert(11, npc(palette::GREEN, 10));
        let (ui, id) = drawn_list(entries, looks, None, Some(1));
        let (_, colour) = name_text(&ui, id, 1);
        let pulsed = ui.pulse.blend_from(palette::GREEN).to_le_bytes();
        assert_eq!(colour, pulsed);
        assert_eq!(name_text(&ui, id, 0).1, palette::RED.to_le_bytes());
        assert_eq!(name_text(&ui, id, 1).0, None);
        // A white ship no player flies without a faction gives its row up
        // in the refresh pass and marks the list dirty.
        let entries = vec![entry(5, 10), entry(5, 11)];
        let mut looks = BTreeMap::new();
        looks.insert(10, npc(palette::RED, 10));
        looks.insert(
            11,
            label::RowLook {
                unaffiliated_npc: true,
                ..npc(palette::WHITE, 10)
            },
        );
        let (ui, id) = drawn_list(entries, looks, None, Some(0));
        assert!(ui.widget::<HudContactList>(id).unwrap().dirty);
    }

    #[test]
    fn update_inactive_shows_the_list_in_the_contact_modes() {
        struct InFlight;
        impl neuron_client::ui::services::UiServices for InFlight {
            fn player_ship(&mut self) -> bool {
                true
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(InFlight);
        let mut reader = IniReader::new();
        let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
        let panel = ui.alloc(Some(Box::new(crate::hud::target::HudTarget {
            expanded: true,
            ..crate::hud::target::HudTarget::default()
        })));
        ui.node_mut(panel)
            .unwrap()
            .set_name(Some(crate::hud::target::NAME));
        ui.register(panel);
        let shown = |ui: &Ui| ui.node(id).unwrap().is(ACTIVE | VISIBLE);
        base::set_hidden_with_children(&mut ui, id, true);
        ui.cursor_drawn = false;
        ui.with_widget(id, (), |w, ui| w.update_inactive(ui, id));
        assert!(!shown(&ui), "without the cursor");
        ui.cursor_drawn = true;
        ui.with_widget(id, (), |w, ui| w.update_inactive(ui, id));
        assert!(shown(&ui));
    }

    /// The labels kept for the client's objects give their font pages back
    /// with the list.
    #[test]
    fn the_labels_give_their_font_pages_back_with_the_list() {
        use crate::test_fonts::{free_pages, paged_text};
        let mut ui = Ui::new(Surface::new(1024, 768));
        let id = ui.create_plain(None);
        let mut list = HudContactList::default();
        for object in [7, 9] {
            let text = Box::new(paged_text(&mut ui));
            let label = label::ObjectLabel {
                text,
                ..label::ObjectLabel::default()
            };
            list.labels.insert(object, label);
        }
        assert_eq!(free_pages(&ui), 0);
        list.on_delete(&mut ui, id);
        assert_eq!(free_pages(&ui), 2);
        assert!(list.labels.is_empty());
    }
}
