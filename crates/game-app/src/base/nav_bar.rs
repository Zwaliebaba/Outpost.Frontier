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
//! per-frame hiding while the cursor is not drawn. The clicks, the
//! services and the fades follow (divergence D1710).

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
const ANIM_SECONDS: u32 = 0x3e99_999a;
const LAYOUT_DELAY: u32 = 0x3e80_0000;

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
    /// A button's click (`SetProperty(0x26)`) the bar took this frame, for
    /// the base frame to run ([`NavBar::take_click`]): its index in
    /// [`Self::buttons`].
    pub clicked: Option<usize>,
}

/// A NavBar click the base frame runs (`NavBar::SetProperty(0x26)`'s
/// action, then `OnButtonClicked`).
#[derive(Clone, Debug, PartialEq)]
pub struct NavBarClick {
    /// The button as the bar had it.
    pub button: NavBarButton,
}

/// `WinControl::CreateStaticControl` with `NavBar::Create`'s arguments: a
/// "StaticControl" child named `name` under `parent`, its mesh at `offset`
/// with no hardpoint, no hit box, no wire and no clear render
/// (`StaticControl::Init`).
fn create_frame_mesh(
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
        // `Field2ec = Ids`: the latch word of the room button's click
        // (`SelectRoomButton`), which the port's clicks do not use yet.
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
    fn layout_tabs(&mut self, ui: &mut Ui, animate: bool) {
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
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// `NavBar::Update`: the children; the bar hidden unless the cursor is
    /// drawn (no fade runs and no NeuroNet screen is up in the port yet),
    /// the tab mesh also hidden without an enabled service tab, disabled
    /// buttons greyed again; then, with the cursor drawn, the layout delay
    /// counts down and the mover runs. The return to the desk and the
    /// queued services are D1710.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        let show = ui.cursor_drawn;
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
        if ui.cursor_drawn {
            if self.layout_delay > 0.0 {
                self.layout_delay = (f64::from(self.layout_delay) - ui.frame_time) as f32;
            } else {
                let _ = self.mover.update(ui, ui.frame_time);
            }
        }
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `SetProperty(0x26)`, a button's click: nothing with a NeuroNet screen
    /// up; swallowed while the bar animates; otherwise the clicked button
    /// is kept for the base frame ([`NavBar::take_click`]). Every other
    /// message is the control's.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        {
            if ui.services.nn_screen_up() {
                return 0;
            }
            if self.mover.is_active() {
                return 1;
            }
            let Some(index) = self.buttons.iter().position(|b| b.control == from) else {
                return 0;
            };
            self.clicked = Some(index);
            return 1;
        }
        base::property(ui, id, self, property)
    }
}

impl NavBar {
    /// The click the bar took this frame, if any (cleared).
    pub fn take_click(&mut self) -> Option<NavBarClick> {
        let index = self.clicked.take()?;
        let button = self.buttons.get(index)?.clone();
        Some(NavBarClick { button })
    }
}
