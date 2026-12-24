//! The navigation bar (`nav_bar.cpp`, `NavBar`): the base-side bar of the
//! room buttons ("ButtonControl1" to "ButtonControl5" of `navbar.ini`) and
//! the service tabs above them ("RoomControl1" to "RoomControl7"), with the
//! maneuver frame and tab meshes behind them.
//!
//! This increment builds the bar's window tree: `NavBar::Create` (the frame
//! and the hidden tab, then `navbar.ini`'s `[BaseFrame]` and its twelve
//! buttons through the factory) and the `[NavBar]` values, the hotspot
//! names' meshes. `NavBarEnsure` makes the bar on entering a room, and
//! `OnLocationEntered` lays it out for the room: `Rebuild` (a room button
//! per `room_switch` hotspot, a tab per other hotspot, the launch tab,
//! the unused controls hidden), the current button, and `Refresh` (the
//! room buttons' highlight, the tabs' state, `LayoutRoomButtons` and
//! `LayoutTabs`, whose slide `NavBar::Update` runs), and the bar's
//! per-frame hiding while the cursor is not drawn. A click is kept for
//! the base frame, which runs its action ([`NavBar::click`]): a stateful
//! hotspot's transition (`ActivateButton`, the room camera's move or a
//! script, then `ScriptDone`), the dealer and desk tabs' swap
//! (`ToggleDealerTabs`) and `OnButtonClicked`'s room switch and dealers.
//! A dealer tab whose dealer character is in the room clicks that
//! character (`FCharacterObject::Slot12`), which the bar may hold until
//! the room is entered (`CharacterClicked`, then `Update`'s pending
//! click); the behaviour script's stop opens the dealer's tab
//! (`NavBarOpenButton`). The clicks run as the interface update returns
//! (`gameflow::base_input`), `Update`'s return to the desk tab in the base
//! frame ([`NavBar::run_update_actions`]).
//! A room button can enter a virtual room (`SelectRoomButton`, with the
//! bar's fade to the room's desk and back, or once the location changes);
//! the bar's scripts are made after its step (D1721).

use std::collections::BTreeMap;

use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::static_control::StaticControlWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::hash::eq_ignore_case;
use neuron_core::id::make_location_id;
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};

use super::character_object::{self, CharacterClickHost, SharedCharacter};
use super::room_data::Hotspot;

/// The bar's layout file (`GetFileSysPath`'s argument).
pub const NAVBAR_INI: &[u8] = b"interface\\baseside\\navbar.ini";

/// The name and the factory class of the bar (`NavBarEnsure`).
pub const NAME: &[u8] = b"NavBar";

/// The mesh an unconfigured button shows (`DefaultMesh`).
pub const DEFAULT_MESH: &[u8] = b"interface\\baseside\\unknown.3db";

/// A bar button (`FNavBarButton`).
#[derive(Clone, Debug, PartialEq)]
pub struct NavBarButton {
    /// The hotspot's tooltip name.
    pub ids_name: Vec<u8>,
    /// The hotspot's name or the room it switches to.
    pub name: Vec<u8>,
    /// A room button (true) or a service tab.
    pub room_switch: bool,
    /// The room's location id, or the hotspot's behaviour.
    pub kind: u32,
    /// The control it drives.
    pub control: NodeId,
    /// The hotspot it came from (its index in the room's hotspots).
    pub hotspot: Option<usize>,
    pub disabled: bool,
    /// `bOpen`: the tab's service is open.
    pub open: bool,
    pub position: [f32; 3],
}

/// What `OnLocationEntered` reads of the client.
pub struct LocationInputs<'a> {
    /// The current room's data.
    pub room: &'a super::room_data::RoomData,
    /// The room's nickname (`RoomData::Nickname`).
    pub nickname: &'a [u8],
    /// The base the player is at (`CurrentBaseId`).
    pub base: u32,
    /// The current location (`GetClientLocationCurrentRoom`).
    pub location: u32,
    /// The base's news items (`GetClientLocationBaseNews`).
    pub news: usize,
    /// `GetPlayerShipArchetypeId() != 0`.
    pub player_ship: bool,
    /// `NnRepair::PlayerNeedsRepair`.
    pub needs_repair: bool,
}

/// The tooltip ids of the hotspot names (`kHotspotIds`).
const HOTSPOT_IDS: [(&[u8], i32); 0x13] = [
    (b"IDS_HOTSPOT_EXIT", 0x1965),
    (b"IDS_HOTSPOT_BAR", 0x196a),
    (b"IDS_HOTSPOT_COMMODITYTRADER", 0x1969),
    (b"IDS_HOTSPOT_EQUIPMENTDEALER", 0x1968),
    (b"IDS_HOTSPOT_SHIPDEALER", 0x196b),
    (b"IDS_HOTSPOT_PLANETSCAPE", 0x1976),
    (b"IDS_HOTSPOT_DECK", 0x1977),
    (b"IDS_HOTSPOT_LAUNCH", 0x196c),
    (b"IDS_NN_REPAIR_YOUR_SHIP", 0x475),
    (b"IDS_HOTSPOT_NEWSVENDOR", 0x1966),
    (b"IDS_HOTSPOT_MISSIONVENDOR", 0x1967),
    (b"IDS_COMMODITYTRADER_NAME", 0x48b),
    (b"IDS_DEALER_FRONT_DESK", 0x196e),
    (b"IDS_EQUIPMENTDEALER_NAME", 0x48c),
    (b"IDS_SHIPDEALER_NAME", 0x48d),
    (b"IDS_EQUIPMENT_ROOM_RIGHT", 0x40e),
    (b"IDS_HOTSPOT_COMMODITYTRADER_ROOM", 0x527),
    (b"IDS_HOTSPOT_EQUIPMENTDEALER_ROOM", 0x528),
    (b"IDS_HOTSPOT_SHIPDEALER_ROOM", 0x529),
];

/// The tab mesh for 1 to 3 service tabs.
const TAB_MESHES: [&[u8]; 3] = [
    b"Interface\\Baseside\\CITY_maneuvertab1.cmp",
    b"Interface\\Baseside\\CITY_maneuvertab2.cmp",
    b"Interface\\Baseside\\CITY_maneuvertab3.cmp",
];

/// The frame mesh for 1 to 5 room buttons.
const BOX_MESHES: [&[u8]; 5] = [
    b"Interface\\HUD\\HUD_maneuverbox2.cmp",
    b"Interface\\HUD\\HUD_maneuverbox3.cmp",
    b"Interface\\HUD\\HUD_maneuverbox4.cmp",
    b"Interface\\HUD\\HUD_maneuverbox5.cmp",
    b"Interface\\HUD\\HUD_maneuverbox6.cmp",
];

/// The tabs' x offsets for 1 to 3 tabs.
const TAB_OFFSETS: [&[u32]; 3] = [
    &[0],
    &[0xbc93_74bc, 0x3c93_74bc],
    &[0xbd17_8d50, 0, 0x3d17_8d50],
];

/// The room buttons' x offsets, rows 2 to 5 in one run (`kRowOffsetData`),
/// then the four dwords past row 5 a sixth to ninth button reads.
const ROW_OFFSETS: [u32; 18] = [
    0x3d05_1eb8,
    0xbd05_1eb8, // 2
    0x3d85_1eb8,
    0,
    0xbd85_1eb8, // 3
    0x3dc7_ae14,
    0x3d05_1eb8,
    0xbd05_1eb8,
    0xbdc7_ae14, // 4
    0x3e05_1eb8,
    0x3d85_1eb8,
    0,
    0xbd85_1eb8,
    0xbe05_1eb8, // 5
    0x0066_8830,
    0x0061_0c1c,
    0x0061_0c24,
    0x0061_0c30,
];

/// Where row `count` starts in [`ROW_OFFSETS`] (row 1 is a zero of its
/// own).
fn row_start(count: usize) -> Option<usize> {
    match count {
        2 => Some(0),
        3 => Some(2),
        4 => Some(5),
        5 => Some(9),
        _ => None,
    }
}

/// `kAnimSeconds`, `kLayoutDelay`.
pub(super) const ANIM_SECONDS: u32 = 0x3e99_999a;
pub(super) const LAYOUT_DELAY: u32 = 0x3e80_0000;

/// `NavBar`.
#[derive(Debug, Default)]
pub struct NavBar {
    pub control: WinControl,
    /// `IniValues`: the `[NavBar]` keys and values (`SetIniValue`), in the
    /// `std::map<std::string>` order.
    pub ini_values: BTreeMap<Vec<u8>, Vec<u8>>,
    /// "ManeuverFrame", the frame mesh behind the room buttons.
    pub maneuver_frame: Option<NodeId>,
    /// "ManeuverTab", the tab mesh behind the service tabs, hidden.
    pub maneuver_tab: Option<NodeId>,
    /// `DefaultMesh`, set at the end of `Create`.
    pub default_mesh: Option<&'static [u8]>,
    /// `Buttons`, front first.
    pub buttons: Vec<NavBarButton>,
    /// `Current`: a button index.
    pub current: Option<usize>,
    /// `VirtualRoom`.
    pub virtual_room: Vec<u8>,
    /// `bReturnToDesk`.
    pub return_to_desk: bool,
    /// `LayoutDelay`.
    pub layout_delay: f32,
    /// The bar's `ButtonMover`.
    pub mover: crate::hud::button_mover::ButtonMover,
    /// The bar's `ButtonScaler`.
    pub scaler: crate::hud::button_mover::ButtonScaler,
    /// `ScaledBackground`: the service's background the scaler grows or
    /// shrinks.
    pub scaled_background: Option<NodeId>,
    /// `ClosingButton`: the service tab that closes.
    pub closing: Option<usize>,
    /// `QueuedOpen`: a service open asked while the bar animated.
    pub queued_open: Option<usize>,
    /// `QueuedClose`: a service close asked while the bar animated.
    pub queued_close: Option<usize>,
    /// `bRepairRedirect`: the repair tab opens once the bar is idle in the
    /// equipment room.
    pub repair_redirect: bool,
    /// `NnRepair::PlayerNeedsRepair` as the location's entry read it.
    pub needs_repair: bool,
    /// `CurrentBaseId` and `GetClientLocationCurrentRoom` as the
    /// location's entry read them.
    pub base: u32,
    pub location: u32,
    /// The bar's own node, the scaled background's parent.
    pub node: Option<NodeId>,
    /// The service finishes' calls outside the bar, kept for the base frame
    /// ([`NavBar::run_update_actions`]).
    pub service_calls: Vec<super::nav_services::ServiceCall>,
    /// A button's click (`SetProperty(0x26)`) the bar took this frame, for
    /// `gameflow::base_input` to run ([`NavBar::take_click`]): its index in
    /// [`Self::buttons`].
    pub clicked: Option<usize>,
    /// `bScriptRunning`: a script of [`NavBar::start_script`] plays.
    pub script_running: bool,
    /// `bCharacterPending`: a character's click held until the bar is up
    /// again ([`NavBar::character_clicked`]).
    pub character_pending: bool,
    /// `PendingCharacter`.
    pub pending_character: Option<SharedCharacter>,
    /// The desk tab `Update`'s return to the desk activates, for the base
    /// frame to run ([`NavBar::run_update_actions`]; D1721).
    pub desk_due: Option<usize>,
    /// `Update` found the pending click due: [`Self::pending_character`] is
    /// clicked as the interface update returns ([`input_due`],
    /// `gameflow::base_input`; D1721).
    pub character_due: bool,
    /// `bFadingOut`, `bFadingIn` and `FadeTimer`: `SelectRoomButton`'s
    /// fade to black and back.
    pub fading_out: bool,
    pub fading_in: bool,
    pub fade_timer: f32,
    /// `GetFadeDuration` as the fade's start read it.
    pub fade_duration: f32,
    /// `bVirtualRoomPending` and `VirtualRoomLocation`: a room button's
    /// virtual room, entered once the location changes.
    pub virtual_room_pending: bool,
    pub virtual_room_location: u32,
    /// The controls whose `+0x2ec` bit 0x10000 `SelectRoomButton` latched
    /// (its first call; the second clears it).
    pub select_latched: Vec<NodeId>,
    /// `Update`'s fade end, left for the base frame
    /// ([`NavBar::run_update_actions`]; D1721).
    pub fade_due: Option<FadeEnd>,
    /// `Update` found the pending virtual room's location changed: the base
    /// frame snaps its desk camera and places the player
    /// ([`NavBar::run_update_actions`]; D1721).
    pub virtual_arrival_due: bool,
    /// A window's `NavBarOpenButton(type)` (the ship dealer's
    /// `BackToShipDealer`), for the base frame to run
    /// ([`NavBar::run_update_actions`]; D1721).
    pub open_button_due: Option<u32>,
    /// `SelectRoomButton`'s second call: the bar is rebuilt and refreshed
    /// by the host with the location's inputs (`Rebuild`, `Refresh`).
    pub rebuild_due: bool,
}

/// The end of the bar's fade (`Update`): the fade out's `CameraToDesk`, or
/// the fade in's `SelectRoomButton(Current)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeEnd {
    CameraToDesk,
    SelectCurrent,
}

/// A NavBar click the base frame runs (`NavBar::SetProperty(0x26)`'s
/// action, then `OnButtonClicked`).
#[derive(Clone, Debug, PartialEq)]
pub struct NavBarClick {
    /// The button's index in [`NavBar::buttons`].
    pub index: usize,
    /// The button as the bar had it.
    pub button: NavBarButton,
}

/// `WinControl::CreateStaticControl` with `NavBar::Create`'s arguments: a
/// "StaticControl" child named `name` under `parent`, its mesh at `offset`
/// with no hardpoint, no hit box, no wire and no clear render
/// (`StaticControl::Init`).
pub(super) fn create_frame_mesh(
    ui: &mut Ui,
    parent: NodeId,
    name: &[u8],
    mesh: &[u8],
    offset: Vector,
) -> Option<NodeId> {
    let id = ui.create_by_class(
        Some(name),
        b"StaticControl",
        Some(parent),
        &mut Payload::None,
    )?;
    ui.with_widget(id, (), |w, ui| {
        if let Some(s) = w.as_any_mut().downcast_mut::<StaticControlWidget>() {
            s.control.init(
                ui,
                id,
                Some(mesh),
                offset,
                None,
                Vector::ZERO,
                false,
                false,
                false,
                true,
                false,
                false,
                true,
                0,
                0,
                false,
                [0.0; 3],
            );
        }
    });
    Some(id)
}

impl NavBar {
    /// `SetIniValue`: the value stored under its key.
    pub fn set_ini_value(&mut self, name: &[u8], value: &[u8]) {
        self.ini_values.insert(name.to_vec(), value.to_vec());
    }

    /// The `[NavBar]` values of the layout file, read after its load.
    fn read_ini_values(&mut self, text: &[u8]) {
        let mut ini = IniReader::new();
        if ini.open(NAVBAR_INI, text.to_vec()) && ini.find_header(b"NavBar") {
            while ini.read_value() {
                self.set_ini_value(&ini.name(), &ini.value_string());
            }
        }
    }
}

impl NavBar {
    /// `OnLocationEntered`: the bar rebuilt for the room, the first button
    /// whose hotspot reads state 1 made current, then `Refresh`.
    pub fn on_location_entered(&mut self, ui: &mut Ui, id: NodeId, inputs: &LocationInputs<'_>) {
        self.return_to_desk = false;
        self.needs_repair = inputs.needs_repair;
        self.base = inputs.base;
        self.location = inputs.location;
        self.rebuild(ui, id, inputs);
        self.current = self.buttons.iter().position(|b| {
            b.hotspot
                .and_then(|h| inputs.room.hotspots.get(h))
                .is_some_and(|h| h.state_read == 1)
        });
        self.refresh(ui, inputs);
    }

    /// `Rebuild`: a button per hotspot of the room (in this virtual room,
    /// the news hotspot only with news), the launch tab where the player
    /// can launch, every unused control reset and hidden.
    fn rebuild(&mut self, ui: &mut Ui, id: NodeId, inputs: &LocationInputs<'_>) {
        self.buttons.clear();
        let mut room_controls: std::collections::VecDeque<Vec<u8>> = (1..10)
            .map(|i| format!("RoomControl{i}").into_bytes())
            .collect();
        let mut button_controls: std::collections::VecDeque<Vec<u8>> = (1..10)
            .map(|i| format!("ButtonControl{i}").into_bytes())
            .collect();
        let room = inputs.room;
        let nickname = inputs.nickname;
        for (index, hotspot) in room.hotspots.iter().enumerate() {
            if let Some(v) = hotspot.virtual_room.as_deref()
                && v != self.virtual_room.as_slice()
            {
                let open = eq_ignore_case(v, b"Deck") || eq_ignore_case(v, b"Planetscape");
                if !open || !self.virtual_room.is_empty() {
                    continue;
                }
            }
            if hotspot.behavior == 2 && inputs.news == 0 {
                continue;
            }
            let name = hotspot.name.as_deref().unwrap_or_default();
            let added = match (&hotspot.set_virtual_room, &hotspot.room_switch) {
                (Some(set), Some(switch)) => self.add_button(
                    ui,
                    id,
                    make_location_id(inputs.base, switch),
                    true,
                    set,
                    name,
                    (&mut room_controls, &mut button_controls),
                ),
                (None, Some(switch)) => self.add_button(
                    ui,
                    id,
                    make_location_id(inputs.base, switch),
                    true,
                    switch,
                    name,
                    (&mut room_controls, &mut button_controls),
                ),
                _ => self.add_button(
                    ui,
                    id,
                    hotspot.behavior.cast_unsigned(),
                    false,
                    name,
                    name,
                    (&mut room_controls, &mut button_controls),
                ),
            };
            if added {
                self.buttons[0].hotspot = Some(index);
                if hotspot.room_switch.as_deref() == Some(self.virtual_room.as_slice()) {
                    self.current = Some(0);
                }
            }
        }
        let launch_room = [&b"Cityscape"[..], b"Deck", b"Planetscape"].contains(&nickname);
        let open = self.virtual_room.is_empty()
            || self.virtual_room == b"Deck"
            || self.virtual_room == b"Planetscape";
        if launch_room && open && inputs.player_ship {
            self.add_button(
                ui,
                id,
                4,
                false,
                b"IDS_HOTSPOT_LAUNCH",
                b"IDS_HOTSPOT_LAUNCH",
                (&mut room_controls, &mut button_controls),
            );
        }
        let mesh = self.default_mesh.unwrap_or(DEFAULT_MESH);
        for name in button_controls.iter().chain(room_controls.iter()) {
            let Some(control) = find_child(ui, id, name) else {
                continue;
            };
            ui.property(control, Property::Mesh(mesh, b""));
            ui.property(control, Property::ToolTip(0));
            ui.property(control, Property::Hidden(true));
            ui.property(control, Property::Inactive(true));
        }
    }

    /// `AddButton(type, _, room_switch, name, ids_name)`: the next unused
    /// "ButtonControlN" (a room button) or "RoomControlN" (a tab) made a
    /// button at the front, shown, with its tooltip and mesh. True when the
    /// control exists. The C++ pops an empty queue past nine buttons; the
    /// port adds none then.
    #[allow(clippy::too_many_arguments)]
    fn add_button(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        kind: u32,
        room_switch: bool,
        name: &[u8],
        ids_name: &[u8],
        queues: (
            &mut std::collections::VecDeque<Vec<u8>>,
            &mut std::collections::VecDeque<Vec<u8>>,
        ),
    ) -> bool {
        let always_room = [
            &b"Cityscape"[..],
            b"Deck",
            b"Planetscape",
            b"IDS_HOTSPOT_DECK",
            b"IDS_HOTSPOT_PLANETSCAPE",
        ]
        .contains(&name);
        let room_switch = room_switch || always_room;
        let (room_controls, button_controls) = queues;
        let control_name = if room_switch {
            button_controls.pop_front()
        } else {
            room_controls.pop_front()
        };
        let Some(control_name) = control_name else {
            return false;
        };
        let Some(control) = find_child(ui, id, &control_name) else {
            return false;
        };
        self.buttons.insert(
            0,
            NavBarButton {
                ids_name: ids_name.to_vec(),
                name: name.to_vec(),
                room_switch,
                kind,
                control,
                hotspot: None,
                disabled: false,
                open: false,
                position: [0.0; 3],
            },
        );
        let ids = HOTSPOT_IDS
            .iter()
            .find(|(n, _)| eq_ignore_case(n, ids_name))
            .map(|(_, v)| *v);
        if ids.is_none() {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                &format!(
                    "Client\\GF\\NavBar.cpp(1328) : *** WARNING: unknown HotspotName = '{}'",
                    String::from_utf8_lossy(ids_name)
                ),
            );
        }
        let ids = ids.unwrap_or(0);
        ui.property(control, Property::Hidden(false));
        ui.property(control, Property::ToolTip(ids));
        if ids == 0x196b && kind == 8 {
            ui.property(control, Property::ToolTip(0x1968));
        }
        // `Field2ec = Ids` is not written: the reference reads it only for
        // `SelectRoomButton`'s latch bit, kept in `select_latched`.
        if !room_switch {
            ui.property(control, Property::Other(0x36, 1, 0));
        }
        if let Some(mesh) = self.ini_values.get(name).cloned() {
            ui.property(control, Property::Mesh(&mesh, b""));
        } else {
            let mesh = self.default_mesh.unwrap_or(DEFAULT_MESH);
            ui.property(control, Property::Mesh(mesh, b""));
            let mut path = Vec::new();
            ui.property(control, Property::GetMeshPath(&mut path, 0x100));
            self.set_ini_value(name, &path);
        }
        true
    }

    /// `Refresh`: outside a virtual room the room button of the current
    /// location highlighted, inside one the button of its room; the desk
    /// tab disabled, the repair tab enabled only when the ship needs
    /// repair, the other tabs enabled; then the layouts.
    fn refresh(&mut self, ui: &mut Ui, inputs: &LocationInputs<'_>) {
        for i in 0..self.buttons.len() {
            let b = self.buttons[i].clone();
            if b.room_switch {
                let here = if self.virtual_room.is_empty() {
                    b.kind == inputs.location
                } else {
                    b.hotspot
                        .and_then(|h| inputs.room.hotspots.get(h))
                        .and_then(|h| h.room_switch.as_deref())
                        == Some(self.virtual_room.as_slice())
                };
                ui.property(b.control, Property::Other(0xc, usize::from(here), 0));
            } else if b.kind == 6 {
                self.buttons[i].disabled = true;
                ui.property(b.control, Property::Inactive(true));
            } else if b.kind == 0xc {
                ui.property(b.control, Property::Inactive(!inputs.needs_repair));
                self.buttons[i].disabled = !inputs.needs_repair;
            } else {
                ui.property(b.control, Property::Inactive(false));
            }
        }
        self.layout_room_buttons(ui);
        self.layout_tabs(ui, true);
    }

    /// `LayoutRoomButtons`: the room buttons (up to five counted) placed
    /// along their row at y 0.007, and the frame mesh of their count. With
    /// no room button the C++ reads the mesh name from row 5's offsets;
    /// the port sets none then (D1710).
    fn layout_room_buttons(&mut self, ui: &mut Ui) {
        let count = self.buttons.iter().filter(|b| b.room_switch).count().min(5);
        let mut at = row_start(count);
        for b in self.buttons.iter().filter(|b| b.room_switch) {
            let x = match at {
                Some(i) => f32::from_bits(ROW_OFFSETS.get(i).copied().unwrap_or(0)),
                None => 0.0,
            };
            let position = Vector::new(x, f32::from_bits(0x3be5_6042), 0.0);
            ui.property(b.control, Property::Offset(position));
            at = at.map(|i| i + 1);
        }
        if count > 0
            && let Some(frame) = self.maneuver_frame
        {
            ui.property(frame, Property::Mesh(BOX_MESHES[count - 1], b""));
        }
    }

    /// `LayoutTabs(animate)`: the enabled tabs (one to three) laid out
    /// 0.065 below the selected room button, slid there through the mover
    /// when animating; the tab mesh and its place; the desk tab starts on
    /// the dealer tab while sliding.
    pub(super) fn layout_tabs(&mut self, ui: &mut Ui, animate: bool) {
        let mut selected: Option<usize> = None;
        let mut last: Option<usize> = None;
        let mut step = 0.0f32;
        let mut first = true;
        let mut first_selected = false;
        for (i, b) in self.buttons.iter().enumerate() {
            if !b.room_switch {
                continue;
            }
            step = 0.0;
            if button_bits(ui, b.control) & 0x40 != 0 {
                selected = Some(i);
                if first {
                    step = f32::from_bits(0xbc23_d70a);
                    first_selected = true;
                    break;
                }
            }
            last = Some(i);
            first = false;
        }
        if !first_selected && last == selected {
            step = f32::from_bits(0x3c23_d70a);
        }
        let Some(selected) = selected else {
            return;
        };
        let mut base = Vector::ZERO;
        ui.property(
            self.buttons[selected].control,
            Property::GetOffset(&mut base),
        );
        let count = self
            .buttons
            .iter()
            .filter(|b| !b.room_switch && !b.disabled)
            .count();
        if count == 0 || count >= 4 {
            return;
        }
        let tab_index = count - 1;
        if tab_index > 0 {
            base.x = (f64::from(base.x) + f64::from(step)) as f32;
        }
        if let Some(tab) = self.maneuver_tab {
            ui.property(tab, Property::Mesh(TAB_MESHES[tab_index], b""));
            let at = Vector::new(
                base.x,
                f32::from_bits(0x3e97_0a3d),
                f32::from_bits(0xbf80_0000),
            );
            ui.property(tab, Property::Offset(at));
        }
        let offsets = TAB_OFFSETS[tab_index];
        self.mover.start(f32::from_bits(ANIM_SECONDS));
        self.layout_delay = f32::from_bits(LAYOUT_DELAY);
        let mut next = 0;
        let mut desk = None;
        let mut dealer = None;
        for i in 0..self.buttons.len() {
            let b = self.buttons[i].clone();
            if b.room_switch {
                continue;
            }
            if !b.disabled {
                let x = f32::from_bits(offsets.get(next).copied().unwrap_or(0));
                next += 1;
                let end = Vector::new(
                    (f64::from(x) + f64::from(base.x)) as f32,
                    (f64::from(base.y) - f64::from(f32::from_bits(0x3d85_1eb8))) as f32,
                    base.z,
                );
                if animate {
                    ui.property(b.control, Property::Offset(base));
                    self.mover.add_button(Some(b.control), base, end);
                } else {
                    ui.property(b.control, Property::Offset(end));
                }
                self.buttons[i].position = [end.x, end.y, end.z];
            }
            if b.kind == 6 {
                desk = Some(i);
            }
            if matches!(b.kind, 5 | 7 | 8) {
                dealer = Some(i);
            }
        }
        if animate && let (Some(d), Some(e)) = (desk, dealer) {
            let p = self.buttons[e].position;
            ui.property(
                self.buttons[d].control,
                Property::Offset(Vector::new(p[0], p[1], p[2])),
            );
        }
    }
}

/// The bar's child named `name` (`WinControl::FindChild`).
fn find_child(ui: &Ui, bar: NodeId, name: &[u8]) -> Option<NodeId> {
    neuron_client::ui::control::find_child(ui, bar, name)
}

/// A button control's `+0x330` bits (0 for another control).
fn button_bits(ui: &mut Ui, control: NodeId) -> u8 {
    ui.with_widget(control, 0, |w, _| {
        w.as_any()
            .downcast_ref::<neuron_client::ui::controls::button::ButtonWidget>()
            .map_or(0, |b| b.button.bits)
    })
}

/// `NavBarEnsure`'s second half: `OnLocationEntered` on the bar.
pub fn location_entered(ui: &mut Ui, bar: NodeId, inputs: &LocationInputs<'_>) {
    ui.with_widget(bar, (), |w, ui| {
        if let Some(nav) = w.as_any_mut().downcast_mut::<NavBar>() {
            nav.on_location_entered(ui, bar, inputs);
        }
    });
}

/// `SelectRoomButton`'s second call on the bar `bar`: `Rebuild`, then
/// `Refresh`, with the location's inputs.
pub fn rebuild(ui: &mut Ui, bar: NodeId, inputs: &LocationInputs<'_>) {
    ui.with_widget(bar, (), |w, ui| {
        if let Some(nav) = w.as_any_mut().downcast_mut::<NavBar>() {
            nav.rebuild(ui, bar, inputs);
            nav.refresh(ui, inputs);
        }
    });
}

/// Registers the "NavBar" factory (`WINFACTORY<NavBar>`).
pub fn register(factory: &mut Factory) {
    factory.register("NavBar", || Box::new(NavBar::default()));
}

/// `NavBarEnsure`'s first half: the "NavBar" window found, or made by the
/// factory under no parent (`WinFactoryCreate("NavBar", "NavBar", 0, 0)`).
/// `OnLocationEntered` follows with the rooms.
pub fn ensure(ui: &mut Ui) -> Option<NodeId> {
    if let Some(id) = ui.find_by_name(NAME) {
        return Some(id);
    }
    ui.create_by_class(Some(NAME), NAME, None, &mut Payload::None)
}

/// What the bar left for the pass after the interface update
/// (`gameflow::base_input`): whether it took a click, and whether its update
/// found the pending character click due.
#[must_use]
pub fn input_due(ui: &Ui) -> (bool, bool) {
    ui.find_by_name(NAME)
        .and_then(|id| ui.widget::<NavBar>(id))
        .map_or((false, false), |b| (b.clicked.is_some(), b.character_due))
}

impl Widget for NavBar {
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
    /// `NavBar::Create`: "ManeuverFrame" at (0, 0.176, -0.5),
    /// "ManeuverTab" at (0, 0.283, -1) and hidden, `Win3D::Create`, then
    /// `navbar.ini` through `LoadIni` (with the bar lent back to its node,
    /// so that the buttons find it), its `[NavBar]` values and the default
    /// mesh.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let frame_at = Vector::new(
            0.0,
            f32::from_bits(0x3e34_3958),
            f32::from_bits(0xbf00_0000),
        );
        self.maneuver_frame = create_frame_mesh(
            ui,
            id,
            b"ManeuverFrame",
            b"Interface\\HUD\\HUD_maneuverbox6.cmp",
            frame_at,
        );
        let tab_at = Vector::new(
            0.0,
            f32::from_bits(0x3e90_624e),
            f32::from_bits(0xbf80_0000),
        );
        self.maneuver_tab = create_frame_mesh(
            ui,
            id,
            b"ManeuverTab",
            b"Interface\\Baseside\\CITY_maneuvertab3.cmp",
            tab_at,
        );
        if let Some(tab) = self.maneuver_tab {
            ui.property(tab, Property::Hidden(true));
        }
        ui.base_create(id, parent);
        // `LoadIni(path)` (slot 28) and the `[NavBar]` values of the same
        // file; a file that cannot be opened gives neither.
        if let Some(text) = ui.services.data_file(NAVBAR_INI) {
            let mut ini = IniReader::new();
            if ini.open(NAVBAR_INI, text.clone()) {
                ui.lend(id, self, |ui| {
                    neuron_client::ui::control::load_ini(ui, id, &mut ini);
                });
            }
            self.read_ini_values(&text);
        }
        self.default_mesh = Some(DEFAULT_MESH);
        self.node = Some(id);
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// `NavBar::Update` (`nav_bar.cpp:647-841`): the children; the bar
    /// hidden unless the cursor is drawn, no fade runs and no NeuroNet
    /// screen is up (`G_bNnScreenUp`), the tab mesh also hidden without an
    /// enabled service tab, disabled buttons greyed again; then, with the
    /// bar up, the return to the desk tab (`bReturnToDesk`, once no dealer
    /// window is up and the bar is idle or the repair tab open), the
    /// layout delay's count down or the mover; the fade's timer; the
    /// pending virtual room once the location changed; the repair
    /// redirect; with the bar up the pending character click (the mover
    /// finished); the queued services. The desk tab's `ActivateButton`,
    /// the fade's ends and the virtual room's desk are left for the base
    /// frame, the character's click for the end of the interface update
    /// ([`NavBar::run_update_actions`], D1721).
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        let up = ui.cursor_drawn && !self.fading() && !ui.services.nn_screen_up();
        // A look around in walk mode keeps the bar while it fades.
        let show = up || (super::base_walk::draws_interface(ui) && !self.fading());
        if let Some(frame) = self.maneuver_frame {
            ui.property(frame, Property::Hidden(!show));
        }
        let tabs = self
            .buttons
            .iter()
            .filter(|b| !b.room_switch && !b.disabled)
            .count();
        if let Some(tab) = self.maneuver_tab {
            ui.property(tab, Property::Hidden(!(show && tabs != 0)));
        }
        for b in &self.buttons {
            ui.property(b.control, Property::Hidden(!show));
            if b.disabled {
                ui.property(b.control, Property::Inactive(true));
            }
        }
        if up {
            // A window's `NavBarOpenButton` ran at the click in the
            // reference: its camera move had hidden the cursor by now, so
            // the desk was not asked for (PT303).
            if self.open_button_due.is_none() {
                self.update_return_to_desk(ui);
            }
            if self.layout_delay > 0.0 {
                self.layout_delay = (f64::from(self.layout_delay) - ui.frame_time) as f32;
            } else {
                self.update_animations(ui);
            }
        }
        self.update_fade(ui);
        if self.virtual_room_pending && self.virtual_room_location != self.location {
            self.virtual_room_pending = false;
            if !self.virtual_room.is_empty() {
                self.virtual_arrival_due = true;
            }
        }
        self.update_repair_redirect(ui);
        self.update_character_pending(ui);
        self.update_queued_services(ui);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NavBar::Draw`: nothing without the cursor, during a fade or while the
    /// mouse pick is blocked, as it is behind the pause menu (PT152); a look
    /// around in walk mode needs neither the cursor nor the pick.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        let walk = super::base_walk::draws_interface(ui);
        let pick = ui.cursor_drawn && !crate::hud::contact_list::mouse_pick_blocked(ui);
        if (walk || pick) && !self.fading() {
            ui.draw_children(id, host);
        }
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `SetProperty(0x26)`, a button's click: nothing with a NeuroNet screen
    /// up; swallowed while the bar animates; otherwise the clicked button
    /// is kept for `gameflow::base_input` ([`NavBar::take_click`]), which runs the
    /// rest ([`NavBar::click`], with the room camera's test). Every other
    /// message is the control's.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        {
            if ui.services.nn_screen_up() {
                return 0;
            }
            if self.is_animating() {
                return 1;
            }
            let Some(index) = self.buttons.iter().position(|b| b.control == from) else {
                return 0;
            };
            self.clicked = Some(index);
            // The oracle's `navclick` record of the button's click (seq 51).
            crate::oracle::trace::note(crate::oracle::trace::Trace::NavClick {
                call: "click",
                kind: i64::from(self.buttons[index].kind),
            });
            return 1;
        }
        base::property(ui, id, self, property)
    }
}

impl NavBar {
    /// `Update`'s return to the desk tab, with the bar up: once the repair
    /// tab is open or the bar idle (`IsAnimating`), and no dealer window (`NN_Dealer`, `NN_ShipTrader`)
    /// exists, no more return and the first desk tab (type 6) activated
    /// from `Current`, by the base frame ([`NavBar::run_update_actions`]).
    pub fn update_return_to_desk(&mut self, ui: &Ui) {
        if !self.return_to_desk {
            return;
        }
        let repair_open = self
            .buttons
            .iter()
            .any(|b| !b.room_switch && b.open && b.kind == 0xc);
        if (repair_open || !self.is_animating())
            && ui.find_by_name(b"NN_Dealer").is_none()
            && ui.find_by_name(b"NN_ShipTrader").is_none()
        {
            self.return_to_desk = false;
            if let Some(desk) = self
                .buttons
                .iter()
                .position(|b| !b.room_switch && b.kind == 6)
            {
                self.desk_due = Some(desk);
            }
        }
    }

    /// `Update`'s pending character click, with the cursor drawn: the
    /// slide finished (`ButtonMover::Finish`) and the character clicked
    /// once the interface update has returned, before the local server's
    /// tick (`gameflow::base_input`, [`NavBar::run_update_actions`]), the
    /// click still pending while it runs. Without a character the click stays
    /// pending.
    pub fn update_character_pending(&mut self, ui: &mut Ui) {
        if !(self.character_pending
            && ui.cursor_drawn
            && !self.fading()
            && !ui.services.nn_screen_up())
        {
            return;
        }
        self.finish_slide(ui);
        if self.pending_character.is_some() {
            self.character_due = true;
        }
    }

    /// The click the bar took this frame, if any (cleared).
    pub fn take_click(&mut self) -> Option<NavBarClick> {
        let index = self.clicked.take()?;
        let button = self.buttons.get(index)?.clone();
        Some(NavBarClick { index, button })
    }
}

/// The client calls the bar's clicks make outside the bar, on the current
/// room (`ActivateButton`, `OnButtonClicked`, `StartScript`, the click of
/// `SetProperty(0x26)` and the character clicks it makes,
/// `FCharacterObject::Slot12`). The interface calls are made by default;
/// the others do nothing by default.
pub trait NavBarCalls {
    /// `NnToolTipHideGlobal`.
    fn tool_tip_hide_global(&mut self, ui: &mut Ui) {
        ui.hide_tooltip();
    }
    /// The room's script behaviour `behavior`: its `+0x0a` flag and kind
    /// (`+0x220`), `None` when the room has none such.
    fn behavior_kind(&mut self, behavior: u32) -> Option<(bool, u32)> {
        let _ = behavior;
        None
    }
    /// `NnMainButtonOnModalOpen`: the NeuroNet bar's open panel closed.
    fn main_button_on_modal_open(&mut self, ui: &mut Ui) {
        crate::neuronet::main_button::on_modal_open(ui);
    }
    /// `HudPostCommand(command, 0)`: posted through the interface
    /// ([`Ui::post_command`]), which the client dispatches through the
    /// HUD's registry when the base's step returns.
    fn hud_post_command(&mut self, ui: &mut Ui, command: u32) {
        ui.post_command(command);
    }
    /// `BaseWalkBeforeInteraction` at a character's click: a walking
    /// player has its place and the room its camera at once, its idle
    /// script when the step is done.
    fn before_interaction(&mut self, ui: &mut Ui) {
        let _ = ui;
    }
    /// `RoomControlGetField1338`: the room's camera moves.
    fn camera_moving(&self) -> bool {
        false
    }
    /// `RoomControlSetField1340`: the skip latch may end the room camera's
    /// move.
    fn set_camera_skippable(&mut self, _on: bool) {}
    /// `RoomControlClearField1338`.
    fn stop_camera_move(&mut self) {}
    /// `GetFadeDuration`.
    fn fade_duration(&self) -> f32 {
        0.0
    }
    /// `SetFadeTarget(target, speed)`.
    fn set_fade_target(&mut self, _target: f32, _speed: f32) {}
    /// `RoomControlSnapCamera(room, name)`: whether the room has the
    /// camera.
    fn snap_camera(&mut self, _name: &[u8]) -> bool {
        false
    }
    /// `PlacePlayerAtSetpoint(name)`: the room's player character put at
    /// the room's setpoint of that name (any case), if both exist.
    fn place_player_at_setpoint(&mut self, _name: &[u8]) {}
    /// `RoomControlTrackCamera(room, name, &NavBar::ScriptDone, bar, 0)`:
    /// whether the move started.
    fn track_camera(&mut self, _name: &[u8]) -> bool {
        false
    }
    /// `RoomControlTrackScriptCamera(room, 0, &NavBar::ScriptDone, bar, 0,
    /// 1)`: whether the move started.
    fn track_script_camera(&mut self) -> bool {
        false
    }
    /// `StartScript`'s sequence (`G_GfScriptManager.CreateSequence(room,
    /// 0)`, the script `name` at the identity frame, bind mode 0, the
    /// letterbox and fade flags, spatial on, no camera restore, priority 1,
    /// `NavBar::ScriptDone` called at its stop) played.
    fn play_script(&mut self, _name: &[u8], _fade: bool, _letterbox: bool) {}
    /// `RoomControlNotifyControllers(room, -1, 3, value)`.
    fn notify_room_buttons(&mut self, _value: i32) {}
    /// `RoomControlFindCharacterByRole(room, role)`: the first character
    /// of the room's slots with the role.
    fn find_character_by_role(&self, _role: i32) -> Option<SharedCharacter> {
        None
    }
    /// The faction marked met in the player's visit flags
    /// (`FCharacterObject::Slot12`'s `GetPlayerVisitFlagsbaseline` and
    /// `SetPlayerVisitFlagsbaseline`; D1721).
    fn mark_faction_met(&mut self, _faction: u32) {}
    /// `StartCharacterBehaviorScript(character, Owner, Placement,
    /// behavior, &OnBehaviorScriptStopped, character)`.
    fn start_character_behavior(&mut self, _character: &SharedCharacter, _behavior: u32) {}
    /// `IServer::GFObjSelect(key, GetPlayerConnectionId())`.
    fn select_object(&mut self, _key: u32) {}
    /// The base's solar marked in the player's visit flags with `flag`
    /// (`GetClientLocationBaseSolarId`, `GetPlayerVisitFlagsbaseline`,
    /// `SetPlayerVisitFlagsbaseline`).
    fn mark_base_visit(&mut self, _flag: u8) {}
    /// `NnInventoryOpenDealer(trade_mode, 0, 0, 0)`.
    fn open_dealer(&mut self, _ui: &mut Ui, _trade_mode: i32) {}
    /// `OnButtonClicked`'s launch (type 4): `CheckLaunchEquipment` (an
    /// equipped engine, power plant and scanner; the first one missing
    /// voiced and its rollover shown), a player ship archetype, then
    /// `GfObjectShip()->PlayLaunchScript()` or, without the Gf ship,
    /// `RequestGameflowMissionBriefing`, and the bar and its room controls
    /// destroyed. Nothing without a launch.
    fn launch(&mut self, _ui: &mut Ui) {}
}

/// The default calls, for tests outside the module.
#[cfg(test)]
pub(crate) mod tests_support {
    /// Every call as the trait's default.
    pub struct DefaultCalls;
    impl super::NavBarCalls for DefaultCalls {}
}

/// What the bar's clicks read of the current room: its hotspots, which
/// the buttons index, and the location (`GetClientLocationCurrentRoom`).
#[derive(Clone, Copy, Debug)]
pub struct NavRoom<'a> {
    pub hotspots: &'a [Hotspot],
    pub location: u32,
}

/// `IsShownWindow(Win3DFindByName(name))`: the window exists, is visible
/// and has a parent.
fn is_shown_window(ui: &Ui, name: &[u8]) -> bool {
    ui.find_by_name(name)
        .and_then(|id| ui.node(id))
        .is_some_and(|n| n.flags & neuron_client::ui::tree::VISIBLE != 0 && n.parent().is_some())
}

impl NavBar {
    /// The hotspot of the button `index`, if it has one.
    pub(super) fn hotspot<'h>(&self, index: usize, room: &NavRoom<'h>) -> Option<&'h Hotspot> {
        self.buttons
            .get(index)?
            .hotspot
            .and_then(|h| room.hotspots.get(h))
    }

    /// `SetProperty(0x26)`'s action on the clicked button `index`, once the
    /// bar took the click (`nav_bar.cpp:843-905`): swallowed while the room
    /// camera moves; a dealer tab whose dealer character is in the room
    /// clicks that character ([`character_object::slot12`]); a stateful hotspot
    /// runs its transition (`ActivateButton` from `Current`, the button
    /// itself when none), anything else its action (`OnButtonClicked`).
    pub fn click(
        &mut self,
        ui: &mut Ui,
        index: usize,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        if calls.camera_moving() {
            return;
        }
        let Some(button) = self.buttons.get(index) else {
            return;
        };
        if !button.room_switch {
            let role = match button.kind {
                5 => 2,
                7 => 3,
                8 => 4,
                _ => 0,
            };
            if role != 0
                && let Some(character) = calls.find_character_by_role(role)
            {
                self.character_slot12(ui, &character, room, calls);
                return;
            }
        }
        if self.hotspot(index, room).is_some_and(|h| h.state_read != 0) {
            let from = *self.current.get_or_insert(index);
            self.activate_button(ui, from, index, room, calls);
            return;
        }
        self.on_button_clicked(ui, index, room, calls);
    }

    /// `OnButtonClicked(Current)`, when there is a current button.
    fn click_current(&mut self, ui: &mut Ui, room: &NavRoom<'_>, calls: &mut dyn NavBarCalls) {
        if let Some(current) = self.current {
            self.on_button_clicked(ui, current, room, calls);
        }
    }

    /// `ActivateButton(From, To)` (`nav_bar.cpp:1659-1774`): `To` made
    /// current; without a hotspot its action at once. `From`'s state
    /// transition naming `To`'s state (`"%d,"`, assumed to lead the entry)
    /// plays the script after that prefix; else `To`'s behaviour moves the
    /// room camera (8 the bar's track, 5 and 7 the wide camera, 6 the desk
    /// camera, 9 and 10 the next scripted track), whose end calls
    /// [`NavBar::script_done`], and a move that does not start runs the
    /// action at once. A
    /// `From` without a hotspot (read through null in the reference) has
    /// no transitions.
    pub fn activate_button(
        &mut self,
        ui: &mut Ui,
        from: usize,
        to: usize,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        calls.tool_tip_hide_global(ui);
        self.current = Some(to);
        let Some(to_hotspot) = self.hotspot(to, room) else {
            self.click_current(ui, room, calls);
            return;
        };
        let key = format!("{},", to_hotspot.state_read.cast_signed()).into_bytes();
        if let Some(from_hotspot) = self.hotspot(from, room) {
            for transition in from_hotspot.state_transitions.iter().flatten() {
                if transition.windows(key.len()).any(|w| w == key.as_slice()) {
                    let name = c_string(&transition[key.len()..]).to_vec();
                    self.start_script(ui, &name, false, false, calls);
                    return;
                }
            }
        }
        let behavior = to_hotspot.behavior;
        match behavior {
            8 => {
                calls.main_button_on_modal_open(ui);
                super::nav_services::notify_service_windows(ui);
                calls.set_camera_skippable(true);
                if calls.track_camera(b"Camera_Track_1") {
                    ui.cursor_drawn = false;
                    self.toggle_dealer_tabs(ui, true);
                    self.return_to_desk = true;
                    return;
                }
                self.toggle_dealer_tabs(ui, true);
                self.return_to_desk = true;
                self.click_current(ui, room, calls);
            }
            5 | 7 => {
                if behavior != 7 {
                    calls.main_button_on_modal_open(ui);
                }
                let camera: &[u8] = if !self.virtual_room.is_empty() && behavior == 5 {
                    b"Camera_Trader_Wide"
                } else {
                    b"Camera_Wide"
                };
                calls.set_camera_skippable(true);
                if !calls.track_camera(camera) {
                    self.click_current(ui, room, calls);
                    return;
                }
                ui.cursor_drawn = false;
                self.return_to_desk = true;
                if behavior != 7 {
                    self.toggle_dealer_tabs(ui, true);
                }
            }
            6 => {
                let v = self.virtual_room.as_slice();
                let camera: &[u8] = if v.is_empty() {
                    b"Camera_0"
                } else if eq_ignore_case(v, b"Trader") {
                    b"Camera_Trader_Desk"
                } else if eq_ignore_case(v, b"Equipment") {
                    b"Camera_Equip_Desk"
                } else if eq_ignore_case(v, b"ShipDealer") {
                    b"Camera_Ship_Desk"
                } else {
                    b"Camera_0"
                };
                if is_shown_window(ui, b"NN_Dealer") && is_shown_window(ui, b"NN_Inventory") {
                    calls.hud_post_command(ui, 0x6b);
                }
                super::nav_services::notify_service_window(ui, b"NN_ShipTrader");
                calls.set_camera_skippable(true);
                calls.stop_camera_move();
                if !calls.track_camera(camera) {
                    self.click_current(ui, room, calls);
                    return;
                }
                ui.cursor_drawn = false;
                self.toggle_dealer_tabs(ui, false);
                self.return_to_desk = false;
            }
            9 | 0xa => {
                calls.set_camera_skippable(false);
                if calls.track_script_camera() {
                    return;
                }
                self.click_current(ui, room, calls);
            }
            _ => self.click_current(ui, room, calls),
        }
    }

    /// `ToggleDealerTabs(show_desk)` (`nav_bar.cpp:1776-1820`): with the
    /// last desk tab (type 6) and the last dealer tab (5, 7 or 8), the one
    /// shown takes the other's place and the other is disabled; showing the
    /// desk first puts an open dealer tab back.
    pub fn toggle_dealer_tabs(&mut self, ui: &mut Ui, show_desk: bool) {
        let mut desk = None;
        let mut dealer = None;
        for (i, b) in self.buttons.iter().enumerate() {
            if b.room_switch {
                continue;
            }
            if b.kind == 6 {
                desk = Some(i);
            } else if matches!(b.kind, 5 | 7 | 8) {
                dealer = Some(i);
            }
        }
        let (Some(desk), Some(dealer)) = (desk, dealer) else {
            return;
        };
        let (shown, hidden) = if show_desk {
            if self.buttons[dealer].open {
                self.buttons[dealer].open = false;
                let p = self.buttons[dealer].position;
                ui.property(
                    self.buttons[dealer].control,
                    Property::Offset(Vector::new(p[0], p[1], p[2])),
                );
            }
            (desk, dealer)
        } else {
            (dealer, desk)
        };
        let mut offset = Vector::ZERO;
        self.buttons[shown].disabled = false;
        ui.property(self.buttons[shown].control, Property::Inactive(false));
        ui.property(
            self.buttons[hidden].control,
            Property::GetOffset(&mut offset),
        );
        ui.property(self.buttons[shown].control, Property::Offset(offset));
        self.buttons[hidden].disabled = true;
        ui.property(self.buttons[hidden].control, Property::Inactive(true));
    }

    /// `StartScript(name, fade, letterbox)` (`nav_bar.cpp:1822-1843`): one
    /// script at a time, played on the current room with
    /// [`NavBar::script_done`] at its stop; the cursor off.
    pub fn start_script(
        &mut self,
        ui: &mut Ui,
        name: &[u8],
        fade: bool,
        letterbox: bool,
        calls: &mut dyn NavBarCalls,
    ) {
        if self.script_running {
            return;
        }
        self.script_running = true;
        calls.play_script(name, fade, letterbox);
        ui.cursor_drawn = false;
    }

    /// `ScriptDone` (`nav_bar.cpp:1845-1852`), the callback of the bar's
    /// camera moves and scripts: no script running, the cursor on, then
    /// the current button's action.
    pub fn script_done(&mut self, ui: &mut Ui, room: &NavRoom<'_>, calls: &mut dyn NavBarCalls) {
        self.script_running = false;
        ui.cursor_drawn = true;
        self.click_current(ui, room, calls);
    }

    /// `OnButtonClicked` (`nav_bar.cpp:1445-1657`) as far as the port has
    /// it: a behaviour 0xb hotspot's `SelectRoomButton`; the current
    /// location's button leaves a virtual room (`SelectRoomButton`), and
    /// does nothing outside one; another room button takes its hotspot's
    /// virtual room (entered once the location changes) and tells the
    /// room's buttons (`RoomControlNotifyControllers`) and the service
    /// windows; the commodity (5) and equipment (8) dealer
    /// tabs mark the base visited and open the dealer (trade mode 1 or 3);
    /// the desk and types 9 and 10 do nothing; type 11 and every type
    /// outside 2 to 12 close a shown inventory (`HudPostCommand(0x6b)`) and tells
    /// the room's buttons; the services are [`Self::click_service`]'s;
    /// the launch tab launches ([`NavBarCalls::launch`]).
    pub fn on_button_clicked(
        &mut self,
        ui: &mut Ui,
        index: usize,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        self.repair_redirect = false;
        let Some(button) = self.buttons.get(index) else {
            return;
        };
        let hotspot = self.hotspot(index, room);
        if hotspot.is_some_and(|h| h.behavior == 0xb) {
            self.select_room_button(ui, index, room, calls);
            return;
        }
        let kind = button.kind;
        if kind != 0 && kind == room.location {
            // A virtual room left.
            if self.virtual_room.is_empty() {
                return;
            }
            self.virtual_room.clear();
            self.select_room_button(ui, index, room, calls);
            return;
        }
        if button.room_switch && kind != 0 && hotspot.is_some() {
            self.virtual_room.clear();
            if let Some(v) = hotspot.and_then(|h| h.set_virtual_room.as_deref()) {
                self.virtual_room = c_string(v).to_vec();
                self.virtual_room_pending = true;
                self.virtual_room_location = room.location;
            }
            calls.notify_room_buttons(kind.cast_signed());
            super::nav_services::notify_service_windows(ui);
            return;
        }
        if self.click_service(ui, index, room, calls) {
            return;
        }
        match kind {
            4 => calls.launch(ui),
            6 | 9 | 0xa => {}
            5 | 8 => {
                calls.mark_base_visit(if kind == 5 { 4 } else { 8 });
                calls.open_dealer(ui, if kind == 5 { 1 } else { 3 });
            }
            _ => {
                if is_shown_window(ui, b"NN_Inventory") {
                    calls.hud_post_command(ui, 0x6b);
                }
                calls.notify_room_buttons(kind.cast_signed());
            }
        }
    }
}

impl NavBar {
    /// A hotspot event of a character (`FHotspot::SendEvent`) with the bar
    /// as its NavBar: the enter (`Slot10`), the leave (`Slot11`) or the
    /// click (`Slot12`).
    pub fn character_hotspot_event(
        &mut self,
        ui: &mut Ui,
        character: &SharedCharacter,
        event: super::hotspot::HotspotEvent,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        let mut host = BarCharacterHost {
            bar: self,
            ui,
            room,
            calls,
        };
        match event {
            super::hotspot::HotspotEvent::Enter => character_object::slot10(character, &mut host),
            super::hotspot::HotspotEvent::Leave => character_object::slot11(character, &mut host),
            super::hotspot::HotspotEvent::Click => character_object::slot12(character, &mut host),
        }
    }

    /// `Character->Slot12(0, {0, 0})` from the bar: the character's click
    /// ([`character_object::slot12`]) with the bar as its NavBar.
    pub fn character_slot12(
        &mut self,
        ui: &mut Ui,
        character: &SharedCharacter,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        character_object::slot12(
            character,
            &mut BarCharacterHost {
                bar: self,
                ui,
                room,
                calls,
            },
        );
    }

    /// `OpenRoleDealer(role)` with the bar as its NavBar
    /// ([`character_object::open_role_dealer`]): the stop of a clicked
    /// character's behaviour script (`OnBehaviorScriptStopped`).
    pub fn open_role_dealer(
        &mut self,
        ui: &mut Ui,
        role: i32,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        character_object::open_role_dealer(
            role,
            &mut BarCharacterHost {
                bar: self,
                ui,
                room,
                calls,
            },
        );
    }

    /// `CharacterClicked(character, role)` (`nav_bar.cpp:1855-1904`): not
    /// while a click is pending (false); a shown `NN_Dealer` takes it
    /// (true). The role's dealer room ("Trader" for 2, "ShipDealer" for 3,
    /// "Equipment" for 4; any other role false), unless the bar's virtual
    /// room is that room (false), and the room button whose hotspot
    /// switches to it (none: false): the click held until the bar is up
    /// again (`Update`), and that button's transition (`ActivateButton`)
    /// or action (`OnButtonClicked`) run; true.
    pub fn character_clicked(
        &mut self,
        ui: &mut Ui,
        character: &SharedCharacter,
        role: i32,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) -> bool {
        if self.character_pending {
            return false;
        }
        if is_shown_window(ui, b"NN_Dealer") {
            return true;
        }
        let room_name: &[u8] = match role {
            4 => b"Equipment",
            2 => b"Trader",
            3 => b"ShipDealer",
            _ => return false,
        };
        if eq_ignore_case(&self.virtual_room, room_name) {
            return false;
        }
        let found = (0..self.buttons.len()).find(|&i| {
            self.buttons[i].room_switch
                && self
                    .hotspot(i, room)
                    .and_then(|h| h.room_switch.as_deref())
                    .is_some_and(|switch| c_string(switch) == room_name)
        });
        let Some(found) = found else {
            return false;
        };
        self.character_pending = true;
        self.pending_character = Some(character.clone());
        if self.hotspot(found, room).is_some_and(|h| h.state_read != 0) {
            let from = *self.current.get_or_insert(found);
            self.activate_button(ui, from, found, room, calls);
            return true;
        }
        self.on_button_clicked(ui, found, room, calls);
        true
    }

    /// `NavBarOpenButton(type)` (`nav_bar.cpp:2022-2049`): a running slide
    /// finished first; the first button of the type (of either kind) runs
    /// its transition (`ActivateButton` from `Current`, the button itself
    /// when none) or its action (`OnButtonClicked`). Nothing during a
    /// repair redirect.
    pub fn open_button(
        &mut self,
        ui: &mut Ui,
        kind: u32,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        if self.repair_redirect {
            return;
        }
        self.finish_slide(ui);
        let Some(index) = self.buttons.iter().position(|b| b.kind == kind) else {
            return;
        };
        if self.hotspot(index, room).is_some_and(|h| h.state_read != 0) {
            let from = *self.current.get_or_insert(index);
            self.activate_button(ui, from, index, room, calls);
            return;
        }
        self.on_button_clicked(ui, index, room, calls);
    }

    /// `bFadingOut || bFadingIn`.
    #[must_use]
    pub fn fading(&self) -> bool {
        self.fading_out || self.fading_in
    }

    /// `Update`'s fade: `FadeTimer` advanced by the frame time (at
    /// extended precision for the compare); at the fade duration the fade
    /// out's end is `CameraToDesk`, the fade in's the cursor shown and
    /// `SelectRoomButton(Current)`, both by the base frame.
    fn update_fade(&mut self, ui: &mut Ui) {
        if !self.fading() {
            return;
        }
        let elapsed = ui.frame_time + f64::from(self.fade_timer);
        #[allow(clippy::cast_possible_truncation)]
        {
            self.fade_timer = elapsed as f32;
        }
        if elapsed < f64::from(self.fade_duration) {
            return;
        }
        if self.fading_out {
            self.fading_out = false;
            self.fade_due = Some(FadeEnd::CameraToDesk);
        } else {
            self.fading_in = false;
            ui.cursor_drawn = true;
            self.fade_due = Some(FadeEnd::SelectCurrent);
        }
    }

    /// `SetFadeTarget(target, 1 / GetFadeDuration())`, the timer at 0.
    fn start_fade(&mut self, target: f32, calls: &mut dyn NavBarCalls) {
        self.fade_duration = calls.fade_duration();
        #[allow(clippy::cast_possible_truncation)]
        let speed = (1.0 / f64::from(self.fade_duration)) as f32;
        calls.set_fade_target(target, speed);
        self.fade_timer = 0.0;
    }

    /// `SelectRoomButton` (`nav_bar.cpp:1119-1155`): nothing for the room
    /// already entered. The first call latches the button's control, makes
    /// it current and fades out, the room camera's move stopped, the
    /// cursor hidden and the service windows told; the second (after the
    /// fade) clears the latch, enters the hotspot's virtual room (or none),
    /// clears `Current` and has the bar rebuilt and refreshed
    /// ([`Self::rebuild_due`]).
    pub fn select_room_button(
        &mut self,
        ui: &mut Ui,
        index: usize,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        let Some(control) = self.buttons.get(index).map(|b| b.control) else {
            return;
        };
        let switch = self
            .hotspot(index, room)
            .and_then(|h| h.room_switch.as_deref())
            .map(c_string);
        if switch == Some(self.virtual_room.as_slice()) {
            return;
        }
        if !self.select_latched.contains(&control) {
            self.select_latched.push(control);
            self.current = Some(index);
            self.start_fade(1.0, calls);
            self.fading_out = true;
            calls.stop_camera_move();
            ui.cursor_drawn = false;
            super::nav_services::notify_service_windows(ui);
            return;
        }
        self.select_latched.retain(|c| *c != control);
        self.virtual_room = switch.map(<[u8]>::to_vec).unwrap_or_default();
        self.current = None;
        self.rebuild_due = true;
    }

    /// `CameraToDesk` (`nav_bar.cpp:1157-1197`): for `Current`'s room the
    /// trader's, equipment's or ship dealer's desk camera snapped and the
    /// player put at its setpoint; any other room but the planetscape and
    /// the deck keeps its camera; those two and a button with no room take
    /// `Camera_0`. Then the fade back in.
    fn camera_to_desk(&mut self, room: &NavRoom<'_>, calls: &mut dyn NavBarCalls) {
        let Some(current) = self.current else {
            return;
        };
        let switch = self
            .hotspot(current, room)
            .and_then(|h| h.room_switch.as_deref())
            .map(c_string);
        let mut default_camera = true;
        if let Some(switch) = switch {
            if let Some((camera, setpoint)) = desk_of(switch) {
                calls.snap_camera(camera);
                calls.place_player_at_setpoint(setpoint);
                default_camera = false;
            } else if !eq_ignore_case(switch, b"Planetscape") && !eq_ignore_case(switch, b"Deck") {
                default_camera = false;
            }
        }
        if default_camera {
            calls.snap_camera(b"Camera_0");
        }
        self.start_fade(0.0, calls);
        self.fading_in = true;
    }

    /// `Update`'s pending virtual room, its location changed: the
    /// trader's, equipment's or ship dealer's desk camera snapped and the
    /// player put at its setpoint.
    fn enter_virtual_room(&mut self, calls: &mut dyn NavBarCalls) {
        if let Some((camera, setpoint)) = desk_of(&self.virtual_room) {
            calls.snap_camera(camera);
            calls.place_player_at_setpoint(setpoint);
        }
    }

    /// What `Update` left for the base frame, in its order (D1721): the
    /// return to the desk's `ActivateButton(Current, desk)`, then the
    /// pending character's click (`Slot12`, which finds the click still
    /// pending), after which nothing is pending.
    pub fn run_update_actions(
        &mut self,
        ui: &mut Ui,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) {
        if let Some(desk) = self.desk_due.take()
            && let Some(from) = self.current
        {
            self.activate_button(ui, from, desk, room, calls);
        }
        if let Some(kind) = self.open_button_due.take() {
            self.open_button(ui, kind, room, calls);
            // The reference's bar opens it at the click, and its update of
            // this frame takes the slide's first step.
            if ui.cursor_drawn
                && !self.fading()
                && !ui.services.nn_screen_up()
                && self.layout_delay <= 0.0
            {
                self.update_animations(ui);
            }
        }
        self.run_service_calls(ui, calls);
        match self.fade_due.take() {
            Some(FadeEnd::CameraToDesk) => self.camera_to_desk(room, calls),
            Some(FadeEnd::SelectCurrent) => {
                if let Some(current) = self.current {
                    self.select_room_button(ui, current, room, calls);
                }
            }
            None => {}
        }
        if std::mem::take(&mut self.virtual_arrival_due) {
            self.enter_virtual_room(calls);
        }
        if std::mem::take(&mut self.character_due)
            && let Some(character) = self.pending_character.clone()
        {
            self.character_slot12(ui, &character, room, calls);
            self.pending_character = None;
            self.character_pending = false;
        }
    }
}

/// A character's click as the bar makes it: the bar is its NavBar
/// (`NavBarCharacterClicked`, `NavBarOpenButton`), the bar's calls the
/// rest.
struct BarCharacterHost<'a, 'r> {
    bar: &'a mut NavBar,
    ui: &'a mut Ui,
    room: &'a NavRoom<'r>,
    calls: &'a mut dyn NavBarCalls,
}

impl CharacterClickHost for BarCharacterHost<'_, '_> {
    fn before_interaction(&mut self) {
        self.calls.before_interaction(self.ui);
    }
    fn any_captured(&self) -> bool {
        self.ui.any_captured()
    }
    fn set_mouse_cursor(&mut self, name: &[u8]) {
        self.ui.set_mouse_cursor(name, false);
    }
    fn tool_tip_hide_global(&mut self) {
        self.calls.tool_tip_hide_global(self.ui);
    }
    fn mark_faction_met(&mut self, faction: u32) {
        self.calls.mark_faction_met(faction);
    }
    fn nav_bar_character_clicked(&mut self, character: &SharedCharacter, role: i32) -> bool {
        self.bar
            .character_clicked(self.ui, character, role, self.room, self.calls)
    }
    fn nav_bar_open_button(&mut self, kind: u32) {
        self.bar.open_button(self.ui, kind, self.room, self.calls);
    }
    fn start_behavior_script(&mut self, character: &SharedCharacter, behavior: u32) {
        self.calls.start_character_behavior(character, behavior);
    }
    fn behavior_kind(&mut self, behavior: u32) -> Option<(bool, u32)> {
        self.calls.behavior_kind(behavior)
    }
    fn select_object(&mut self, key: u32) {
        self.calls.select_object(key);
    }
}

/// The bytes before the first NUL (the C string the reference reads).
/// The desk camera and the player's setpoint of a dealer's room (any
/// case): the trader's, the equipment dealer's and the ship dealer's.
fn desk_of(room: &[u8]) -> Option<(&'static [u8], &'static [u8])> {
    if eq_ignore_case(room, b"Trader") {
        Some((b"Camera_Trader_Desk", b"Player_Trader"))
    } else if eq_ignore_case(room, b"Equipment") {
        Some((b"Camera_Equip_Desk", b"Player_Equip"))
    } else if eq_ignore_case(room, b"ShipDealer") {
        Some((b"Camera_Ship_Desk", b"Player_Ship"))
    } else {
        None
    }
}

/// The bytes before the first NUL (a C string's `strcmp` view).
pub(super) fn c_str(bytes: &[u8]) -> &[u8] {
    c_string(bytes)
}

fn c_string(bytes: &[u8]) -> &[u8] {
    bytes.split(|&b| b == 0).next().unwrap_or(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::room_camera::{CameraDone, CameraMove};
    use crate::base::room_data::{Frame, RoomCamera};
    use neuron_client::engine::camera::ViewCamera;
    use neuron_client::ui::tree::ACTIVE;
    use neuron_client::ui::widescreen::Surface;

    fn ui() -> Ui {
        let mut ui = Ui::new(Surface::new(1024, 768));
        neuron_client::ui::controls::register(&mut ui.factory);
        ui
    }

    /// A service tab of type `kind` on a new button control, from the
    /// hotspot `hotspot`.
    fn tab(ui: &mut Ui, name: &[u8], kind: u32, hotspot: Option<usize>) -> NavBarButton {
        let control = ui
            .create_by_class(Some(name), b"ButtonControl", None, &mut Payload::None)
            .expect("the control");
        NavBarButton {
            ids_name: name.to_vec(),
            name: name.to_vec(),
            room_switch: false,
            kind,
            control,
            hotspot,
            disabled: false,
            open: false,
            position: [0.0; 3],
        }
    }

    fn hotspot(behavior: i32, state_read: u32, transition: Option<&[u8]>) -> Hotspot {
        Hotspot {
            name: None,
            room_switch: None,
            virtual_room: None,
            set_virtual_room: None,
            behavior,
            state_send: 0,
            state_read,
            state_transitions: [None, transition.map(<[u8]>::to_vec), None, None],
        }
    }

    fn view() -> ViewCamera {
        ViewCamera::new((1024, 768), 30.0, 1.0, 1000.0)
    }

    /// The bar's calls over one room's camera move, recording the rest.
    struct Calls {
        camera: ViewCamera,
        cameras: Vec<RoomCamera>,
        camera_move: CameraMove,
        modal_opens: u32,
        scripts: Vec<Vec<u8>>,
        visits: Vec<u8>,
        dealers: Vec<i32>,
        /// The room's characters (`RoomControlFindCharacterByRole`).
        characters: Vec<SharedCharacter>,
        factions: Vec<u32>,
        /// The behaviour scripts started: the character's key and the
        /// behaviour.
        behaviors: Vec<(u32, u32)>,
        selects: Vec<u32>,
        notified: Vec<i32>,
        launches: u32,
        /// `SetFadeTarget`'s calls.
        fades: Vec<(f32, f32)>,
        /// The cameras snapped and the setpoints the player was put at.
        snaps: Vec<Vec<u8>>,
        placed: Vec<Vec<u8>>,
    }

    impl Calls {
        /// A room whose `Camera_Wide` stands 10 to the right.
        fn new() -> Calls {
            let camera = view();
            let wide = RoomCamera {
                name: Some(b"Camera_Wide".to_vec()),
                frame: Frame {
                    pos: [10.0, 0.0, 0.0],
                    orient: camera.orientation,
                },
                fov: camera.half_fov_x_deg,
                near: camera.z_near,
                far: camera.z_far,
            };
            Calls {
                camera,
                cameras: vec![wide],
                camera_move: CameraMove::default(),
                modal_opens: 0,
                scripts: Vec::new(),
                visits: Vec::new(),
                dealers: Vec::new(),
                characters: Vec::new(),
                factions: Vec::new(),
                behaviors: Vec::new(),
                selects: Vec::new(),
                notified: Vec::new(),
                launches: 0,
                fades: Vec::new(),
                snaps: Vec::new(),
                placed: Vec::new(),
            }
        }

        /// The camera move run to its end: its callback.
        fn finish_move(&mut self) -> Option<CameraDone> {
            for _ in 0..100 {
                let done = self.camera_move.update(&mut self.camera, 0.1, false);
                if done.is_some() {
                    return done;
                }
            }
            None
        }
    }

    impl NavBarCalls for Calls {
        fn main_button_on_modal_open(&mut self, _ui: &mut Ui) {
            self.modal_opens += 1;
        }
        fn camera_moving(&self) -> bool {
            self.camera_move.moving
        }
        fn set_camera_skippable(&mut self, on: bool) {
            self.camera_move.skippable = on;
        }
        fn stop_camera_move(&mut self) {
            self.camera_move.stop();
        }
        fn track_camera(&mut self, name: &[u8]) -> bool {
            self.camera_move.track(
                &self.camera,
                &self.cameras,
                name,
                Some(CameraDone::NavBarScriptDone),
            )
        }
        fn play_script(&mut self, name: &[u8], _fade: bool, _letterbox: bool) {
            self.scripts.push(name.to_vec());
        }
        fn mark_base_visit(&mut self, flag: u8) {
            self.visits.push(flag);
        }
        fn open_dealer(&mut self, _ui: &mut Ui, trade_mode: i32) {
            self.dealers.push(trade_mode);
        }
        fn notify_room_buttons(&mut self, value: i32) {
            self.notified.push(value);
        }
        fn launch(&mut self, _ui: &mut Ui) {
            self.launches += 1;
        }
        fn find_character_by_role(&self, role: i32) -> Option<SharedCharacter> {
            self.characters
                .iter()
                .find(|c| c.borrow().role == role)
                .cloned()
        }
        fn mark_faction_met(&mut self, faction: u32) {
            self.factions.push(faction);
        }
        fn start_character_behavior(&mut self, character: &SharedCharacter, behavior: u32) {
            self.behaviors
                .push((character.borrow().props.key, behavior));
        }
        fn select_object(&mut self, key: u32) {
            self.selects.push(key);
        }
        fn fade_duration(&self) -> f32 {
            0.5
        }
        fn set_fade_target(&mut self, target: f32, speed: f32) {
            self.fades.push((target, speed));
        }
        fn snap_camera(&mut self, name: &[u8]) -> bool {
            self.snaps.push(name.to_vec());
            true
        }
        fn place_player_at_setpoint(&mut self, name: &[u8]) {
            self.placed.push(name.to_vec());
        }
    }

    /// A room button (0) of the location `kind` from the hotspot `hotspot`.
    fn room_button(ui: &mut Ui, kind: u32, hotspot: usize) -> NavBarButton {
        NavBarButton {
            room_switch: true,
            ..tab(ui, b"RoomControl1", kind, Some(hotspot))
        }
    }

    /// A behaviour 0xb hotspot's `SelectRoomButton`: the fade out with the
    /// cursor hidden and the button current; its end snaps the trader's
    /// desk camera and puts the player at its setpoint, then fades in;
    /// the fade in's end shows the cursor and enters the virtual room,
    /// the bar to be rebuilt. The room entered selects nothing more.
    #[test]
    fn a_room_switch_hotspot_fades_to_the_desk_of_its_virtual_room() {
        let mut ui = ui();
        ui.cursor_drawn = true;
        let mut spot = hotspot(0xb, 0, None);
        spot.room_switch = Some(b"Trader\0".to_vec());
        let spots = [spot];
        let room = NavRoom {
            hotspots: &spots,
            location: 0x1234,
        };
        let mut bar = NavBar {
            buttons: vec![room_button(&mut ui, 0x55, 0)],
            location: 0x1234,
            ..NavBar::default()
        };
        let mut calls = Calls::new();
        bar.on_button_clicked(&mut ui, 0, &room, &mut calls);
        assert!(bar.fading_out && !ui.cursor_drawn);
        assert_eq!(bar.current, Some(0));
        assert_eq!(calls.fades, [(1.0, 2.0)]);
        // Under the duration nothing ends.
        ui.frame_time = 0.25;
        bar.update_fade(&mut ui);
        assert_eq!(bar.fade_due, None);
        bar.update_fade(&mut ui);
        assert_eq!(bar.fade_due, Some(FadeEnd::CameraToDesk));
        bar.run_update_actions(&mut ui, &room, &mut calls);
        assert_eq!(calls.snaps, [b"Camera_Trader_Desk".to_vec()]);
        assert_eq!(calls.placed, [b"Player_Trader".to_vec()]);
        assert_eq!(calls.fades[1], (0.0, 2.0));
        assert!(bar.fading_in && !bar.fading_out);
        bar.update_fade(&mut ui);
        bar.update_fade(&mut ui);
        assert!(ui.cursor_drawn && !bar.fading());
        bar.run_update_actions(&mut ui, &room, &mut calls);
        assert_eq!(bar.virtual_room, b"Trader");
        assert_eq!(bar.current, None);
        assert!(bar.rebuild_due && bar.select_latched.is_empty());
        bar.on_button_clicked(&mut ui, 0, &room, &mut calls);
        assert!(!bar.fading(), "the room already entered");
    }

    /// The bar hides while a NeuroNet screen is up (`G_bNnScreenUp`), and
    /// shows again once it goes.
    #[test]
    fn the_bar_hides_while_a_neuronet_screen_is_up() {
        struct Screen(std::rc::Rc<std::cell::Cell<bool>>);
        impl neuron_client::ui::services::UiServices for Screen {
            fn nn_screen_up(&mut self) -> bool {
                self.0.get()
            }
        }
        let mut ui = ui();
        ui.cursor_drawn = true;
        let up = std::rc::Rc::new(std::cell::Cell::new(true));
        ui.services = Box::new(Screen(up.clone()));
        let mut bar = NavBar {
            buttons: vec![tab(&mut ui, b"RoomControl1", 5, None)],
            ..NavBar::default()
        };
        let control = bar.buttons[0].control;
        let id = ui
            .create_by_class(Some(b"Root"), b"StaticControl", None, &mut Payload::None)
            .expect("a node");
        let hidden =
            |ui: &Ui| ui.node(control).unwrap().flags & neuron_client::ui::tree::VISIBLE == 0;
        bar.update(&mut ui, id);
        assert!(hidden(&ui));
        up.set(false);
        bar.update(&mut ui, id);
        assert!(!hidden(&ui));
    }

    /// A room button whose hotspot sets a virtual room: entered once the
    /// location changes, at its desk.
    #[test]
    fn a_room_buttons_virtual_room_is_entered_at_its_desk() {
        let mut ui = ui();
        let mut spot = hotspot(0, 0, None);
        spot.set_virtual_room = Some(b"Equipment".to_vec());
        let spots = [spot];
        let room = NavRoom {
            hotspots: &spots,
            location: 0x1234,
        };
        let mut bar = NavBar {
            buttons: vec![room_button(&mut ui, 0x77, 0)],
            location: 0x1234,
            ..NavBar::default()
        };
        let mut calls = Calls::new();
        bar.on_button_clicked(&mut ui, 0, &room, &mut calls);
        assert_eq!(calls.notified, [0x77]);
        assert!(bar.virtual_room_pending);
        assert_eq!(bar.virtual_room, b"Equipment");
        // `Update` before and after the location changes.
        let id = ui
            .create_by_class(Some(b"Root"), b"StaticControl", None, &mut Payload::None)
            .expect("a node");
        bar.update(&mut ui, id);
        assert!(!bar.virtual_arrival_due);
        bar.location = 0x77;
        bar.update(&mut ui, id);
        assert!(bar.virtual_arrival_due && !bar.virtual_room_pending);
        bar.run_update_actions(&mut ui, &room, &mut calls);
        assert_eq!(calls.snaps, [b"Camera_Equip_Desk".to_vec()]);
        assert_eq!(calls.placed, [b"Player_Equip".to_vec()]);
    }

    /// A bar with the commodity dealer's tab (0, behaviour 5, state 2) and
    /// the disabled desk tab (1, behaviour 6, state 1), the desk current.
    fn dealer_bar(ui: &mut Ui) -> NavBar {
        let mut bar = NavBar {
            buttons: vec![
                tab(ui, b"RoomControl1", 5, Some(1)),
                tab(ui, b"RoomControl2", 6, Some(0)),
            ],
            current: Some(1),
            ..NavBar::default()
        };
        bar.buttons[1].disabled = true;
        bar
    }

    fn active(ui: &Ui, b: &NavBarButton) -> bool {
        ui.node(b.control).unwrap().flags & ACTIVE != 0
    }

    /// `ActivateButton` with behaviour 5: the wide camera tracked and
    /// skippable, the cursor off, the desk shown; the move's end
    /// (`ScriptDone`) gives the cursor back and opens the commodity dealer.
    #[test]
    fn a_dealer_tab_moves_the_camera_then_opens_the_dealer() {
        let mut ui = ui();
        let mut bar = dealer_bar(&mut ui);
        let hotspots = [hotspot(6, 1, None), hotspot(5, 2, None)];
        let room = NavRoom {
            hotspots: &hotspots,
            location: 0x1234,
        };
        let mut calls = Calls::new();
        ui.cursor_drawn = true;
        bar.click(&mut ui, 0, &room, &mut calls);
        assert_eq!(bar.current, Some(0));
        assert!(calls.camera_move.moving && calls.camera_move.skippable);
        assert_eq!(calls.camera_move.done, Some(CameraDone::NavBarScriptDone));
        assert_eq!(calls.modal_opens, 1);
        assert!(!ui.cursor_drawn, "the cursor off while the camera moves");
        assert!(bar.return_to_desk);
        assert!(!bar.buttons[1].disabled && bar.buttons[0].disabled);
        assert!(calls.dealers.is_empty(), "not before the move ends");
        // A click while the camera moves is swallowed.
        bar.click(&mut ui, 1, &room, &mut calls);
        assert_eq!(bar.current, Some(0));
        let mut done = None;
        for _ in 0..100 {
            done = calls.camera_move.update(&mut calls.camera, 0.1, false);
            if done.is_some() {
                break;
            }
        }
        assert_eq!(done, Some(CameraDone::NavBarScriptDone));
        assert_eq!(calls.camera.position[0], 10.0);
        bar.script_done(&mut ui, &room, &mut calls);
        assert!(ui.cursor_drawn);
        assert_eq!(calls.visits, [4], "the base's commodity visit flag");
        assert_eq!(calls.dealers, [1], "the commodity dealer");
    }

    /// The launch tab (type 4, not a room switch) launches; nothing else
    /// is told.
    #[test]
    fn the_launch_tab_launches() {
        let mut ui = ui();
        let mut bar = dealer_bar(&mut ui);
        bar.buttons[1].kind = 4;
        bar.buttons[1].room_switch = false;
        bar.buttons[1].hotspot = None;
        let room = NavRoom {
            hotspots: &[],
            location: 0x1234,
        };
        let mut calls = Calls::new();
        bar.on_button_clicked(&mut ui, 1, &room, &mut calls);
        assert_eq!(calls.launches, 1);
        assert!(calls.notified.is_empty() && calls.dealers.is_empty());
    }

    /// `From`'s state transition naming `To`'s state plays the script after
    /// the prefix instead of moving the camera, one at a time; its stop
    /// runs `To`'s action.
    #[test]
    fn a_state_transition_plays_its_script() {
        let mut ui = ui();
        let mut bar = dealer_bar(&mut ui);
        let hotspots = [
            hotspot(6, 1, Some(b"2,scripts\\desk_to_dealer.thn")),
            hotspot(5, 2, None),
        ];
        let room = NavRoom {
            hotspots: &hotspots,
            location: 0x1234,
        };
        let mut calls = Calls::new();
        ui.cursor_drawn = true;
        bar.click(&mut ui, 0, &room, &mut calls);
        assert_eq!(calls.scripts, [b"scripts\\desk_to_dealer.thn".to_vec()]);
        assert!(!calls.camera_move.moving, "no camera move");
        assert!(bar.script_running && !ui.cursor_drawn);
        assert!(bar.buttons[1].disabled, "the tabs stay");
        bar.start_script(&mut ui, b"other.thn", false, false, &mut calls);
        assert_eq!(calls.scripts.len(), 1, "one script at a time");
        bar.script_done(&mut ui, &room, &mut calls);
        assert!(!bar.script_running && ui.cursor_drawn);
        assert_eq!(calls.dealers, [1]);
    }

    /// `ToggleDealerTabs`: the shown tab enabled at the other's place, the
    /// other disabled; showing the desk puts an open dealer tab back.
    #[test]
    fn the_dealer_and_desk_tabs_swap() {
        let mut ui = ui();
        let mut bar = dealer_bar(&mut ui);
        let dealer_at = Vector::new(0.1, 0.2, 0.0);
        let desk_at = Vector::new(-0.1, 0.2, 0.0);
        ui.property(bar.buttons[0].control, Property::Offset(dealer_at));
        ui.property(bar.buttons[1].control, Property::Offset(desk_at));
        bar.buttons[0].open = true;
        bar.buttons[0].position = [0.3, 0.2, 0.0];
        bar.toggle_dealer_tabs(&mut ui, true);
        assert!(!bar.buttons[0].open, "the open dealer tab put back");
        assert!(bar.buttons[0].disabled && !active(&ui, &bar.buttons[0]));
        assert!(!bar.buttons[1].disabled && active(&ui, &bar.buttons[1]));
        let offset = |ui: &mut Ui, b: &NavBarButton| {
            let mut v = Vector::ZERO;
            ui.property(b.control, Property::GetOffset(&mut v));
            v
        };
        let back = Vector::new(0.3, 0.2, 0.0);
        assert_eq!(offset(&mut ui, &bar.buttons[0]), back);
        assert_eq!(
            offset(&mut ui, &bar.buttons[1]),
            back,
            "at the dealer's place"
        );
        bar.toggle_dealer_tabs(&mut ui, false);
        assert!(!bar.buttons[0].disabled && active(&ui, &bar.buttons[0]));
        assert!(bar.buttons[1].disabled && !active(&ui, &bar.buttons[1]));
        assert_eq!(offset(&mut ui, &bar.buttons[0]), back);
        // Without both tabs nothing changes.
        bar.buttons.remove(1);
        bar.toggle_dealer_tabs(&mut ui, true);
        assert!(!bar.buttons[0].disabled);
    }

    /// The trader (role 2, key 9, behaviour 77, faction 5) of the room.
    fn trader() -> SharedCharacter {
        character_object::test_character(0x1234, 9, 2, 77, 5)
    }

    /// A dealer tab with its dealer character in the room clicks the
    /// character (`Slot12`): no room button leads to "Trader", so the bar
    /// leaves the click and the behaviour script plays, the character
    /// selected on the server. The script's stop (`OpenRoleDealer(2)`)
    /// opens the commodity tab (`NavBarOpenButton(5)`): its camera move,
    /// then `ScriptDone`, the dealer.
    #[test]
    fn a_dealer_tab_clicks_its_character_whose_script_opens_the_dealer() {
        let mut ui = ui();
        let mut bar = dealer_bar(&mut ui);
        let hotspots = [hotspot(6, 1, None), hotspot(5, 2, None)];
        let room = NavRoom {
            hotspots: &hotspots,
            location: 0x1234,
        };
        let mut calls = Calls::new();
        calls.characters.push(trader());
        ui.cursor_drawn = true;
        bar.click(&mut ui, 0, &room, &mut calls);
        assert_eq!(calls.factions, [5], "the faction met");
        assert_eq!(calls.behaviors, [(9, 77)], "the behaviour script");
        assert_eq!(calls.selects, [9], "GFObjSelect");
        assert!(!bar.character_pending && bar.pending_character.is_none());
        assert_eq!(bar.current, Some(1), "the tab not activated");
        assert!(!calls.camera_move.moving && calls.dealers.is_empty());

        // `OnBehaviorScriptStopped`.
        bar.open_role_dealer(&mut ui, 2, &room, &mut calls);
        assert_eq!(bar.current, Some(0));
        assert!(calls.camera_move.moving, "the wide camera");
        assert!(!ui.cursor_drawn);
        assert_eq!(calls.finish_move(), Some(CameraDone::NavBarScriptDone));
        bar.script_done(&mut ui, &room, &mut calls);
        assert!(ui.cursor_drawn);
        assert_eq!(calls.visits, [4]);
        assert_eq!(calls.dealers, [1], "the commodity dealer");
    }

    /// A character without a behaviour opens its role's tab at once.
    #[test]
    fn a_character_without_a_behaviour_opens_its_tab() {
        let mut ui = ui();
        let mut bar = dealer_bar(&mut ui);
        let hotspots = [hotspot(6, 1, None), hotspot(5, 2, None)];
        let room = NavRoom {
            hotspots: &hotspots,
            location: 0x1234,
        };
        let mut calls = Calls::new();
        calls
            .characters
            .push(character_object::test_character(0x1234, 9, 2, u32::MAX, 5));
        ui.cursor_drawn = true;
        bar.click(&mut ui, 0, &room, &mut calls);
        assert!(calls.behaviors.is_empty() && calls.selects.is_empty());
        assert_eq!(bar.current, Some(0));
        assert_eq!(calls.finish_move(), Some(CameraDone::NavBarScriptDone));
        bar.script_done(&mut ui, &room, &mut calls);
        assert_eq!(calls.dealers, [1]);
    }

    /// With the room button leading to "Trader" the bar holds the click
    /// (`CharacterClicked`): that button's action runs (here the current
    /// location's own button, which does nothing), and once the bar is up
    /// `Update`'s pending click clicks the character again, which the bar
    /// leaves while it is pending: the behaviour script plays. A shown
    /// `NN_Dealer` takes a click.
    #[test]
    fn the_bar_holds_a_character_click_until_its_room_is_entered() {
        let mut ui = ui();
        let mut bar = dealer_bar(&mut ui);
        let mut trader_room = tab(&mut ui, b"ButtonControl1", 0x1234, Some(2));
        trader_room.room_switch = true;
        bar.buttons.push(trader_room);
        let mut switch = hotspot(-1, 0, None);
        switch.room_switch = Some(b"Trader\0".to_vec());
        let hotspots = [hotspot(6, 1, None), hotspot(5, 2, None), switch];
        let room = NavRoom {
            hotspots: &hotspots,
            location: 0x1234,
        };
        let mut calls = Calls::new();
        calls.characters.push(trader());
        ui.cursor_drawn = false;
        bar.click(&mut ui, 0, &room, &mut calls);
        assert!(bar.character_pending && bar.pending_character.is_some());
        assert!(calls.behaviors.is_empty(), "held");
        assert!(calls.notified.is_empty(), "already in the room");
        // A second click while one is pending: the bar leaves it.
        let second = trader();
        assert!(!bar.character_clicked(&mut ui, &second, 2, &room, &mut calls));

        // Not before the bar is up.
        bar.update_character_pending(&mut ui);
        bar.run_update_actions(&mut ui, &room, &mut calls);
        assert!(calls.behaviors.is_empty() && bar.character_pending);
        ui.cursor_drawn = true;
        bar.update_character_pending(&mut ui);
        assert!(bar.character_due);
        bar.run_update_actions(&mut ui, &room, &mut calls);
        assert_eq!(calls.behaviors, [(9, 77)]);
        assert_eq!(calls.selects, [9]);
        assert!(!bar.character_pending && bar.pending_character.is_none());
        assert!(!bar.character_due);

        // A shown dealer window takes the click.
        let parent = ui
            .create_by_class(Some(b"Panel"), b"ButtonControl", None, &mut Payload::None)
            .expect("the parent");
        ui.create_by_class(
            Some(b"NN_Dealer"),
            b"ButtonControl",
            Some(parent),
            &mut Payload::None,
        )
        .expect("the window");
        assert!(is_shown_window(&ui, b"NN_Dealer"));
        assert!(bar.character_clicked(&mut ui, &second, 2, &room, &mut calls));
        assert!(!bar.character_pending);
    }

    /// `Update`'s return to the desk: once no dealer window is up and the
    /// bar is idle, the desk tab is activated from the dealer tab (its
    /// desk camera, the tabs swapped back).
    #[test]
    fn the_bar_returns_to_the_desk_once_the_dealer_closes() {
        let mut ui = ui();
        let mut bar = dealer_bar(&mut ui);
        let hotspots = [hotspot(6, 1, None), hotspot(5, 2, None)];
        let room = NavRoom {
            hotspots: &hotspots,
            location: 0x1234,
        };
        let mut calls = Calls::new();
        let mut desk = calls.cameras[0].clone();
        desk.name = Some(b"Camera_0".to_vec());
        desk.frame.pos = [0.0; 3];
        calls.cameras.push(desk);
        ui.cursor_drawn = true;
        bar.click(&mut ui, 0, &room, &mut calls);
        assert_eq!(calls.finish_move(), Some(CameraDone::NavBarScriptDone));
        bar.script_done(&mut ui, &room, &mut calls);
        assert!(bar.return_to_desk);

        // The dealer's window up: no return.
        let window = ui
            .create_by_class(
                Some(b"NN_Dealer"),
                b"ButtonControl",
                None,
                &mut Payload::None,
            )
            .expect("the window");
        bar.update_return_to_desk(&ui);
        assert!(bar.return_to_desk && bar.desk_due.is_none());
        ui.delete_tree(window);

        bar.update_return_to_desk(&ui);
        assert!(!bar.return_to_desk);
        assert_eq!(bar.desk_due, Some(1));
        bar.run_update_actions(&mut ui, &room, &mut calls);
        assert_eq!(bar.desk_due, None);
        assert_eq!(bar.current, Some(1));
        assert!(calls.camera_move.moving, "the desk camera");
        assert!(!bar.buttons[0].disabled && bar.buttons[1].disabled);
        assert_eq!(calls.finish_move(), Some(CameraDone::NavBarScriptDone));
        assert_eq!(calls.camera.position[0], 0.0);
    }

    /// `BackToShipDealer`: the dealer window closes and the bar opens the
    /// ship dealer's tab in one call (`nn_dealer.cpp:1116-1122`), so the
    /// update between them does not go back to the desk; the camera keeps
    /// the dealer's view and the desk tab stays (PT303).
    #[test]
    fn a_due_open_keeps_the_bar_from_the_desk() {
        let mut ui = ui();
        let node = ui
            .create_by_class(None, b"ButtonControl", None, &mut Payload::None)
            .expect("a node for the update");
        let mut bar = dealer_bar(&mut ui);
        let hotspots = [hotspot(6, 1, None), hotspot(5, 2, None)];
        let room = NavRoom {
            hotspots: &hotspots,
            location: 0x1234,
        };
        let mut calls = Calls::new();
        let mut desk = calls.cameras[0].clone();
        desk.name = Some(b"Camera_0".to_vec());
        desk.frame.pos = [0.0; 3];
        calls.cameras.push(desk);
        ui.cursor_drawn = true;
        bar.click(&mut ui, 0, &room, &mut calls);
        assert_eq!(calls.finish_move(), Some(CameraDone::NavBarScriptDone));
        bar.script_done(&mut ui, &room, &mut calls);
        assert!(bar.return_to_desk && ui.cursor_drawn);
        let kept = calls.camera.position;

        // No dealer window is up any more, the open is due.
        let kind = bar.buttons[0].kind;
        bar.open_button_due = Some(kind);
        bar.update(&mut ui, node);
        assert_eq!(bar.desk_due, None);
        bar.run_update_actions(&mut ui, &room, &mut calls);
        assert_eq!(bar.current, Some(0), "the dealer's tab");
        assert!(bar.return_to_desk);
        assert!(bar.buttons[0].disabled && !bar.buttons[1].disabled);
        assert!(!calls.camera_move.moving, "the camera is there already");
        assert_eq!(calls.camera.position, kept);
    }
}
