//! `HUD_Maneuvers` (`hud_maneuvers.cpp`, the `[Maneuvers]` section of
//! `hud.ini`): the maneuver bar at the top of the screen, with a button per
//! `maneuver` line (FreeFlight, Goto, Dock, Formation), the frame behind
//! them, the tab under the selected one and the cruise button.
//!
//! The port so far: the construction (`HUD_Maneuvers::HUD_Maneuvers` with
//! its `maneuver` lines, and `Create`), the show and hide of `Update` and
//! `UpdateInactive`, and the shown bar's layout (`UpdateButtons`,
//! `UpdateTabAndCruise`, `SetFrameButtonCount`) over the player ship's
//! behaviour manager, which the bar reads through the [`ManeuverFlight`]
//! its owner hands it each frame ([`set_flight`], [`ManeuverFlight::read`]).
//! The commands (`OnEvent`, the buttons' `SetProperty`) queue for the
//! client, which applies them with the throttle ramp, `RequestManeuver`
//! and `ActivateManeuver` ([`super::maneuver_input`]), with its voices and
//! the formation request's `OnResult`. With the player's "auto hide
//! maneuver bar" option the bar is drawn only under the mouse.

use neuron_client::ui::children::{
    ButtonInit, StaticInit, create_button_control, create_static_control,
};
use neuron_client::ui::control::{WinControl, base, ray_hits_box};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::services::MontageTile;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};

use super::HudItem;
use crate::player_behavior::PlayerShip;
use game_sim::ai::behavior::EvaluateResult;
use neuron_client::ui::controls::button::ButtonWidget;
use neuron_client::ui::pulse::palette;

/// The factory's section.
pub const SECTION: &[u8] = b"Maneuvers";
/// The window's name and class name.
pub const NAME: &[u8] = b"HUD_Maneuvers";
/// The frame's mesh `Create` loads (nine buttons' worth).
pub const FRAME_MESH: &[u8] = b"Interface\\HUD\\HUD_maneuverbox9.cmp";
/// The tab's mesh (`kTabMesh`).
pub const TAB_MESH: &[u8] = b"Interface\\Baseside\\CITY_maneuvertab1.cmp";
/// The cruise button's mesh.
pub const CRUISE_MESH: &[u8] = b"interface\\HUD\\hud_mnvrwarp.3db";

/// `kGameOptInterfaceGroup`.
pub const OPT_INTERFACE_GROUP: u32 = 0x06;
/// `kGameOptHud`.
pub const OPT_HUD: u32 = 0x0a;

/// `kManeuverCommands`: the behaviour name -> button command table.
const COMMANDS: [(&[u8], i32); 4] = [
    (b"Dock", 0x79),
    (b"Goto", 0x7a),
    (b"Formation", 0x7f),
    (b"FreeFlight", 0xc6),
];

/// `kButtonHomeOffsets`: the four buttons' rest offsets.
const BUTTON_HOME_OFFSETS: [[f32; 3]; 4] = [
    [0.0, 0.231, 0.3],
    [-0.12, 0.231, 0.015],
    [-0.07, 0.231, 0.015],
    [-0.03, 0.231, 0.015],
];

/// `kFrameMeshes`: the frame's mesh by the count of buttons it holds.
pub const FRAME_MESHES: [Option<&[u8]>; 10] = [
    None,
    Some(b"Interface\\HUD\\HUD_maneuverbox2.cmp"),
    Some(b"Interface\\HUD\\HUD_maneuverbox3.cmp"),
    Some(b"Interface\\HUD\\HUD_maneuverbox4.cmp"),
    Some(b"Interface\\HUD\\HUD_maneuverbox5.cmp"),
    Some(b"Interface\\HUD\\HUD_maneuverbox6.cmp"),
    Some(b"Interface\\HUD\\HUD_maneuverbox7.cmp"),
    Some(b"Interface\\HUD\\HUD_maneuverbox8.cmp"),
    Some(b"Interface\\HUD\\HUD_maneuverbox9.cmp"),
    Some(b"Interface\\HUD\\HUD_maneuverbox9.cmp"),
];

/// The behaviour ids `UpdateButtons` and `UpdateTabAndCruise` test.
const BEHAVIOR_GOTO: i32 = 2;
const BEHAVIOR_DOCK: i32 = 7;
const BEHAVIOR_FREE_FLIGHT: i32 = 0x13;

/// What the bar reads of the player's ship (`GetPlayerObjRW`, its
/// behaviour manager and engine), which its owner hands it each frame
/// ([`set_flight`]) before the interface's update.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManeuverFlight {
    /// `CurrentBehaviorIndex`.
    pub behavior: i32,
    /// The behaviour ids for which `external_player_evaluate` answers
    /// `EvalSkip`, of the ids the `maneuver` lines name.
    pub skipped: Vec<i32>,
    /// `GetPlayerEngineCruiseActive`.
    pub cruise_active: bool,
    /// `IsTargetTradeLaneDisrupted` ([`target_lane_disrupted`]).
    pub target_lane_disrupted: bool,
    /// `HudIsMousePickBlocked`.
    pub mouse_pick_blocked: bool,
}

impl ManeuverFlight {
    /// The ship's state the bar reads, asking its behaviour manager
    /// (`external_player_evaluate`) for each id in `ids` (the
    /// `maneuver` lines' behaviour ids, [`maneuver_ids`]). `None`
    /// without a ship. The owner reads it only when the bar's `Update`
    /// will lay the bar out, so that the manager is asked on the frames
    /// the reference asks it.
    #[must_use]
    pub fn read(ship: &mut PlayerShip<'_>, ids: &[i32], mouse_pick_blocked: bool) -> Option<Self> {
        let h = ship.ship?;
        let world = &mut *ship.world;
        if !world.ensure_behavior_manager(h) {
            return None;
        }
        let behavior = world.behavior_manager(h)?.state.behavior;
        let mut skipped = Vec::new();
        for &id in ids {
            // `UpdateButtons` asks only for the ids it does not refuse
            // first (-1 and 0x12 away from the current behaviour).
            if (id == -1 || id == 0x12) && behavior != id {
                continue;
            }
            let answer =
                world.with_behavior_manager(h, |m, w| m.external_player_evaluate(w, h, id));
            if answer == Some(EvaluateResult::Skip) && !skipped.contains(&id) {
                skipped.push(id);
            }
        }
        let target_lane_disrupted = target_lane_disrupted(world, h);
        Some(Self {
            behavior,
            skipped,
            cruise_active: ship.engine_cruise_active(),
            target_lane_disrupted,
            mouse_pick_blocked,
        })
    }
}

/// `IsTargetTradeLaneDisrupted`: the player ship's target is a trade-lane
/// ring (type bit 0x80) and an equipped object whose shields
/// (`HudSampleShieldHitPoints`) are at or below zero, or not a number.
#[must_use]
pub fn target_lane_disrupted(
    world: &mut game_sim::object::World,
    ship: game_sim::object::ObjHandle,
) -> bool {
    let Some(target) = world
        .inspect(ship)
        .and_then(|i| i.ship)
        .and_then(|s| s.target)
    else {
        return false;
    };
    let Some(o) = world.get(target) else {
        return false;
    };
    if o.simple.type_bits & 0x80 == 0 || !o.is(game_sim::object::class::EQ_OBJ) {
        return false;
    }
    let Some(e) = o.as_equipped() else {
        return false;
    };
    let (_, cur) = super::shield::sample(o.simple.id, e);
    cur.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
}

/// The behaviour ids of the bar's `maneuver` lines, in order.
#[must_use]
pub fn maneuver_ids(ui: &Ui, window: NodeId) -> Vec<i32> {
    ui.widget::<HudManeuvers>(window)
        .map(|m| m.maneuvers.iter().map(|m| m.behavior_id).collect())
        .unwrap_or_default()
}

/// Hands the bar the player ship's state for the next update (`None`:
/// no ship).
pub fn set_flight(ui: &mut Ui, window: NodeId, flight: Option<ManeuverFlight>) {
    if let Some(m) = ui.widget_mut::<HudManeuvers>(window) {
        m.flight = flight;
    }
}

/// The key commands `Create` registers, in its order.
pub const EVENTS: [u32; 0x18] = [
    0x74, 0x76, 0x79, 0x7a, 0x7b, 0x77, 0x78, 0x7e, 0x7f, 0x80, 0xc6, 0x45, 0x81, 0x82, 0x83, 0x84,
    0x86, 0x85, 0x87, 0x88, 0x43, 0x44, 0x04, 0x0f,
];

/// `HudLookupNamedValue`: the first entry whose name equals `name`
/// ignoring case.
fn lookup_command(name: &[u8]) -> Option<i32> {
    COMMANDS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|&(_, v)| v)
}

/// One `maneuver` line (`FHudManeuver`):
/// `maneuver = <behaviour>, <tooltip ids>, <ids>, <mesh>, <gray mesh>`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Maneuver {
    /// Value 0 (`TString<32>`).
    pub name: Vec<u8>,
    /// Value 3.
    pub mesh: Vec<u8>,
    /// Value 4.
    pub gray_mesh: Vec<u8>,
    /// Value 1 (`ftol`): the button's tooltip.
    pub tooltip_ids: i32,
    /// Value 2 (`ftol`).
    pub ids2: i32,
    /// The button's key command ([`COMMANDS`], else 0).
    pub command: i32,
    /// `BehaviorTypes::get_behavior_id(name)`.
    pub behavior_id: i32,
    /// Written by `UpdateButtons`.
    pub selected: bool,
    /// The `ButtonMontage` tiles of the two meshes.
    pub montage_tile: Option<MontageTile>,
    pub gray_montage_tile: Option<MontageTile>,
}

/// `get_value_float(index)` (a `float`) through `ftol`.
fn value_int(reader: &mut IniReader, index: u32) -> i32 {
    let value = reader.value_float(index) as f32;
    neuron_core::num::trunc_to_i32(f64::from(value))
}

impl Maneuver {
    /// The line the reader is on.
    fn read(reader: &mut IniReader, ui: &mut Ui) -> Self {
        // `TString<32>` keeps 31 bytes.
        let mut name = reader.value_string_at(0);
        name.truncate(31);
        let tooltip_ids = value_int(reader, 1);
        let ids2 = value_int(reader, 2);
        let mut mesh = reader.value_string_at(3);
        mesh.truncate(127);
        let command = lookup_command(&name).unwrap_or(0);
        let behavior_id = game_sim::ai::state_graph::behavior_id(&name);
        let mut gray_mesh = reader.value_string_at(4);
        gray_mesh.truncate(127);
        let montage_tile = ui.montage_tile(&mesh);
        let gray_montage_tile = ui.montage_tile(&gray_mesh);
        Self {
            name,
            mesh,
            gray_mesh,
            tooltip_ids,
            ids2,
            command,
            behavior_id,
            selected: false,
            montage_tile,
            gray_montage_tile,
        }
    }
}

/// The window (`HUD_Maneuvers`'s `WinControl` face).
#[derive(Default)]
pub struct HudManeuvers {
    pub control: WinControl,
    /// `Buttons` (+0x36c), "ManeuverButton0" to "ManeuverButton3".
    pub buttons: [Option<NodeId>; 4],
    /// The `maneuver` lines (+0x37c).
    pub maneuvers: Vec<Maneuver>,
    /// +0x38c `FormationState`: 0 after construction; 1 with the
    /// formation request sent, 2 or 3 after its answer (`OnResult`).
    pub formation_state: i32,
    /// +0x390 `FormationTarget`: the watched ship whose formation the
    /// request asks to join, by id; none after construction.
    pub formation_target: Option<u32>,
    /// +0x398: (0.039, 0.039, 0) after construction.
    pub field398: Vector,
    /// +0x3a4, +0x3a8: -1 after construction.
    pub field3a4: i32,
    pub field3a8: i32,
    /// +0x3ac: 100 after construction.
    pub trail_distance: f32,
    /// +0x3b0.
    pub trail_field14: f32,
    /// +0x3b4: `SetFrameButtonCount`'s last count (`Create` leaves 9, the
    /// constructor 0).
    pub frame_button_count: i32,
    /// +0x3b8 "ManeuverFrame".
    pub frame: Option<NodeId>,
    /// +0x3bc "ManeuverTab".
    pub tab: Option<NodeId>,
    /// +0x3c0: 1 once the tab carries [`TAB_MESH`].
    pub tab_mesh_reset: i32,
    /// +0x3c4 "ManeuverCruiseButton".
    pub cruise_button: Option<NodeId>,
    /// +0x3c8: 0x13 after construction.
    pub field3c8: i32,
    pub byte3cc: u8,
    pub byte3cd: u8,
    /// +0x3d0, +0x3dc: the frame's and the tab's half extents from their
    /// meshes.
    pub frame_half_extents: Vector,
    pub tab_half_extents: Vector,
    /// +0x3e8: the throttle ramp of the commands 0x43 and 0x44.
    pub throttle_rate: f32,
    /// The player ship's state its owner handed it ([`set_flight`]).
    pub flight: Option<ManeuverFlight>,
    /// The commands the bar took, for the client to apply
    /// ([`super::maneuver_input::apply`]).
    pub pending: Vec<super::maneuver_input::ManeuverCommand>,
}

/// The children `Create` makes, in its order.
#[derive(Default)]
struct Children {
    frame: Option<NodeId>,
    frame_half_extents: Option<Vector>,
    buttons: [Option<NodeId>; 4],
    tab: Option<NodeId>,
    tab_half_extents: Option<Vector>,
    cruise_button: Option<NodeId>,
}

/// The static controls' arguments: no wire render and no clear render.
fn statics(offset: Vector) -> StaticInit<'static> {
    StaticInit {
        offset,
        no_wire_render: true,
        no_clear_render: true,
        ..StaticInit::default()
    }
}

/// The buttons' half extents.
const BUTTON_HALF: Vector = Vector::new(0.014, 0.014, 0.0);

/// A button: the "ui_select_item" sound, an action button, hidden (the
/// reference sets a maneuver button's home offset before the hide, which
/// reads none of it).
fn button(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    mesh: &[u8],
    position: Vector,
    tooltip: i32,
    command: i32,
) -> Option<NodeId> {
    let button = create_button_control(
        ui,
        id,
        name,
        Some(mesh),
        &ButtonInit {
            sound: Some(b"ui_select_item"),
            position,
            half_extents: BUTTON_HALF,
            action_button: 1,
            tooltip,
            command,
            ..ButtonInit::default()
        },
    );
    if let Some(button) = button {
        ui.property(button, Property::Hidden(true));
    }
    button
}

/// `WinControlHalfExtentsFromMesh`: `{box[0], box[2], 0}` of the control's
/// mesh, `None` without a box (D1101).
fn half_extents_from_mesh(ui: &Ui, id: Option<NodeId>) -> Option<Vector> {
    let b = ui.win_control(id?)?.mesh.as_ref().and_then(|m| m.aabb())?;
    Some(Vector::new(b[0], b[2], 0.0))
}

/// `ControlBoxTransform` and `Win3DRayHitsAabbHalfExtents`: whether the ray
/// meets the box `half` where the bar's part `id` stands.
fn part_hit(ui: &Ui, id: Option<NodeId>, half: Vector, ray: Vector) -> bool {
    id.and_then(|id| {
        let position = ui.node(id)?.position;
        Some(ui.win_control(id)?.hit_transform(position))
    })
    .is_some_and(|at| ray_hits_box(half, &at, ray))
}

impl Children {
    fn create(ui: &mut Ui, id: NodeId, maneuvers: &[Maneuver]) -> Self {
        let frame = create_static_control(
            ui,
            id,
            b"ManeuverFrame",
            Some(FRAME_MESH),
            &statics(Vector::new(0.0, 0.176, -0.5)),
        );
        let frame_half_extents = half_extents_from_mesh(ui, frame);
        let empty = Maneuver::default();
        let mut buttons = [None; 4];
        for (i, slot) in buttons.iter_mut().enumerate() {
            let [x, y, z] = BUTTON_HOME_OFFSETS[i];
            let position = Vector::new(x, y, z);
            // The reference reads the first four elements whatever the
            // vector holds; a shorter list gives empty buttons (D1130).
            let maneuver = maneuvers.get(i).unwrap_or(&empty);
            let name = format!("ManeuverButton{i}");
            let made = button(
                ui,
                id,
                name.as_bytes(),
                &maneuver.mesh,
                position,
                maneuver.tooltip_ids,
                maneuver.command,
            );
            if let Some(c) = made.and_then(|b| ui.win_control_mut(b)) {
                c.home_offset = position;
            }
            *slot = made;
        }
        let tab = create_static_control(
            ui,
            id,
            b"ManeuverTab",
            Some(TAB_MESH),
            &statics(Vector::new(0.0, 0.292, -1.0)),
        );
        if let Some(tab) = tab {
            ui.property(tab, Property::Hidden(true));
        }
        let tab_half_extents = half_extents_from_mesh(ui, tab);
        let cruise_button = button(
            ui,
            id,
            b"ManeuverCruiseButton",
            CRUISE_MESH,
            Vector::new(0.0, 0.297, 0.0),
            0xbf9,
            0x45,
        );
        Self {
            frame,
            frame_half_extents,
            buttons,
            tab,
            tab_half_extents,
            cruise_button,
        }
    }
}

impl HudManeuvers {
    /// `HUD_Maneuvers::OnEvent`: the flight commands, queued for the
    /// client ([`super::maneuver_input`]). The brake key's release always;
    /// with the pick blocked or the letterbox up only the strafe keys'
    /// releases; otherwise nothing without the player ship's behaviour
    /// manager (the HUD's last [`ManeuverFlight`]).
    pub fn on_event(&mut self, ui: &mut Ui, msg: u32, gates: super::EventGates) -> bool {
        use super::maneuver_input::ManeuverCommand as C;
        if msg == 0x78 && !gates.key_down {
            self.pending.push(C::BrakeReverse(false));
            return true;
        }
        if gates.mouse_pick_blocked || ui.services.letterbox_visible() {
            if !(0x85..=0x88).contains(&msg) || gates.key_down {
                return false;
            }
            self.pending.push(C::StrafeBurst(0));
            return true;
        }
        let Some(flight) = self.flight.as_ref().filter(|_| gates.player_ship) else {
            return false;
        };
        let current = flight.behavior;
        match msg {
            0x81 | 0x82 => self.pending.push(C::Trail(msg == 0x81)),
            0x83 => self.pending.push(C::Request(5)),
            // A strafe key down gives its direction; a release the first
            // strafe key still held (`KeyMapIsCommandHeld`), else none.
            0x85..=0x88 => self.pending.push(C::StrafeBurst(if gates.key_down {
                i32::try_from(msg - 0x84).unwrap_or(0)
            } else {
                gates
                    .strafe_held
                    .iter()
                    .position(|&held| held)
                    .map_or(0, |i| i32::try_from(i + 1).unwrap_or(0))
            })),
            0x45 => self.pending.push(C::ToggleCruise),
            // USER_CANCEL: the main button's open panel takes it first;
            // the turret view (without the rear view) is left through
            // `HudPostCommand(0xbf, 0)`; with a maneuver or cruise
            // running, it cancels them. (A failed free-flight request
            // answering false is D2005's.)
            0x0f => {
                if main_button_has_active_panel(ui) {
                    return false;
                }
                let (turret, rear) = super::status_views(ui);
                if !rear && turret {
                    ui.post_command(0xbf);
                    return true;
                }
                let maneuver = current != -1 && current != 0x13;
                if maneuver || flight.cruise_active {
                    self.pending.push(C::Cancel);
                }
            }
            0x77 => self.pending.push(C::ToggleEngine),
            0x78 => self.pending.push(C::BrakeReverse(true)),
            0x43 => self.throttle_rate = if gates.key_down { 1.0 } else { 0.0 },
            0x44 => {
                self.pending.push(C::StopCruise);
                self.throttle_rate = if gates.key_down { -1.0 } else { 0.0 };
            }
            // The mouse wheel's throttle step by 0.2 toward the wheel's sign
            // (`GetClientMouseWheel`), applied by the client.
            0x04 => self.pending.push(C::ThrottleStep(gates.wheel)),
            0x74 | 0x76 | 0x79..=0x7b | 0x7e..=0x80 | 0xc6 => {
                if let Some(i) = self
                    .maneuvers
                    .iter()
                    .take(4)
                    .position(|m| m.command == msg.cast_signed())
                {
                    self.activate(ui, i);
                }
            }
            _ => return false,
        }
        true
    }

    /// `ActivateManeuver`'s gates (the player, the pick), queued.
    fn activate(&mut self, ui: &mut Ui, index: usize) {
        if !ui.services.player_ship() || super::contact_list::mouse_pick_blocked(ui) {
            return;
        }
        self.pending
            .push(super::maneuver_input::ManeuverCommand::Activate(index));
    }

    /// The bar's state for [`super::maneuver_input::apply`].
    #[must_use]
    pub fn bar_state(&self) -> super::maneuver_input::BarState {
        super::maneuver_input::BarState {
            behavior_ids: self.maneuvers.iter().map(|m| m.behavior_id).collect(),
            names: self.maneuvers.iter().map(|m| m.name.clone()).collect(),
            trail_distance: self.trail_distance,
            trail_field14: self.trail_field14,
            field3a4: self.field3a4,
            field3a8: self.field3a8,
            formation_state: self.formation_state,
            formation_target: self.formation_target,
            request_sent: false,
        }
    }

    /// The state [`super::maneuver_input::apply`] changed.
    pub fn set_bar_state(&mut self, bar: &super::maneuver_input::BarState) {
        self.trail_distance = bar.trail_distance;
        self.trail_field14 = bar.trail_field14;
        self.field3a4 = bar.field3a4;
        self.field3a8 = bar.field3a8;
        self.formation_state = bar.formation_state;
        self.formation_target = bar.formation_target;
    }

    /// `UpdateButtons`: each of the four buttons (in the order 0, 2, 1,
    /// 3) shown, available or gray, the frame sized to the count, the
    /// shown buttons laid out from the left, then the tab and the cruise
    /// button under the current behaviour.
    fn update_buttons(&mut self, ui: &mut Ui) {
        let Some(flight) = self.flight.clone() else {
            return;
        };
        let current = flight.behavior;
        let grey = palette::GREY.to_le_bytes();
        let mut last_shown = None;
        let mut shown = 0;
        for index in [0usize, 2, 1, 3] {
            // The reference reads the four elements whatever the vector
            // holds (D1130); a missing one is an empty maneuver here.
            let Some(maneuver) = self.maneuvers.get_mut(index) else {
                continue;
            };
            let id = maneuver.behavior_id;
            maneuver.selected = false;
            let available = if (id == -1 || id == 0x12) && current != id {
                false
            } else if flight.skipped.contains(&id) {
                (id == BEHAVIOR_DOCK && flight.target_lane_disrupted) || current == id
            } else {
                true
            };
            let (mesh, tile, gray_mesh, gray_tile) = (
                maneuver.mesh.clone(),
                maneuver.montage_tile,
                maneuver.gray_mesh.clone(),
                maneuver.gray_montage_tile,
            );
            let Some(button) = self.buttons[index] else {
                continue;
            };
            shown += 1;
            ui.property(button, Property::Hidden(false));
            if available {
                last_shown = Some(index);
                ui.property(button, Property::Colour(grey, false));
                let is_current = id == current;
                ui.property(button, Property::Other(0x0c, usize::from(is_current), 0));
                let mut gray = is_current;
                if !gray && !flight.mouse_pick_blocked {
                    let ray = ui.mouse_ray();
                    gray = ui.with_widget(button, false, |w, ui| w.hit_test(ui, button, ray));
                }
                let (mesh, tile) = if gray && !gray_mesh.is_empty() {
                    (gray_mesh, gray_tile)
                } else {
                    (mesh, tile)
                };
                ui.property(button, Property::Mesh(&mesh, b""));
                if let Some(b) = ui.widget_mut::<ButtonWidget>(button) {
                    b.button.montage_tile = tile;
                }
            } else {
                ui.property(button, Property::Mesh(&gray_mesh, b""));
                if let Some(b) = ui.widget_mut::<ButtonWidget>(button) {
                    b.button.montage_tile = gray_tile;
                }
                ui.property(button, Property::Colour(grey, true));
            }
        }
        if let Some(index) = last_shown {
            self.maneuvers[index].selected = true;
        }
        self.set_frame_button_count(ui, shown);
        // The visible buttons left to right, 0.04 apart, centred (an even
        // count starts half a step to the right).
        let start: f32 = if shown & 1 != 0 { 0.0 } else { 0.02 };
        let step = 0.04_f32;
        let mut x = (f64::from(start) - f64::from(shown / 2) * f64::from(step)) as f32;
        // The reference walks `Buttons[]` as far as the vector's size.
        for &button in self.buttons.iter().take(self.maneuvers.len()) {
            let Some(button) = button else {
                continue;
            };
            if !ui.node(button).is_some_and(|n| n.is(VISIBLE)) {
                continue;
            }
            ui.property(button, Property::Offset(Vector::new(x, 0.1777, 0.5)));
            x = (f64::from(x) + f64::from(step)) as f32;
        }
        self.update_tab_and_cruise(ui, current, flight.cruise_active);
    }

    /// `UpdateTabAndCruise`: the tab and the cruise button hidden away
    /// from FreeFlight, Goto, Dock and the behaviours 3 and 5; else the
    /// tab under the button of the behaviour (Goto: 1, Dock: 2, else 0)
    /// and the cruise button beside it, lit while the engine cruises.
    fn update_tab_and_cruise(&mut self, ui: &mut Ui, behavior: i32, cruise_active: bool) {
        let (Some(tab), Some(cruise)) = (self.tab, self.cruise_button) else {
            return;
        };
        if ![BEHAVIOR_FREE_FLIGHT, BEHAVIOR_GOTO, 3, 5, BEHAVIOR_DOCK].contains(&behavior) {
            ui.property(tab, Property::Hidden(true));
            ui.property(cruise, Property::Hidden(true));
            return;
        }
        ui.property(tab, Property::Hidden(false));
        let anchor = match behavior {
            BEHAVIOR_GOTO => self.buttons[1],
            BEHAVIOR_DOCK => self.buttons[2],
            _ => self.buttons[0],
        };
        let mut offset = Vector::ZERO;
        if let Some(anchor) = anchor {
            ui.property(anchor, Property::GetOffset(&mut offset));
        }
        if self.tab_mesh_reset != 1 {
            self.tab_mesh_reset = 1;
            ui.property(tab, Property::Mesh(TAB_MESH, b""));
            if let Some(half) = half_extents_from_mesh(ui, Some(tab)) {
                self.tab_half_extents = half;
            }
        }
        offset.x = (f64::from(offset.x) + f64::from(offset.x)) as f32;
        offset.y = 0.294;
        offset.z = -1.0;
        ui.property(tab, Property::Offset(offset));
        ui.property(cruise, Property::Hidden(false));
        if behavior != BEHAVIOR_GOTO
            && behavior != BEHAVIOR_FREE_FLIGHT
            && behavior != BEHAVIOR_DOCK
        {
            offset.x = (f64::from(offset.x) - f64::from(0.032_f32)) as f32;
        }
        offset.y = 0.297;
        offset.z = 0.0;
        ui.property(cruise, Property::Offset(offset));
        ui.property(cruise, Property::Other(0x0c, usize::from(cruise_active), 0));
    }

    /// `SetFrameButtonCount(count)` for a count `UpdateButtons` gives:
    /// on a change the frame's mesh for the count (at most 9) and its
    /// half extents grown (x 1.1, y 2.5), and this window's fixed box and
    /// hit offset. (The reference's -1, which counts the maneuvers the
    /// manager does not refuse, has no caller here.)
    fn set_frame_button_count(&mut self, ui: &mut Ui, count: i32) {
        if self.frame_button_count == count {
            return;
        }
        self.frame_button_count = count.min(9);
        let mesh = usize::try_from(self.frame_button_count)
            .ok()
            .and_then(|i| FRAME_MESHES.get(i).copied().flatten());
        if let Some(frame) = self.frame {
            // A null path: the reference's `SetProperty(4, nullptr)`
            // clears the mesh as an empty path does.
            ui.property(frame, Property::Mesh(mesh.unwrap_or(b""), b""));
        }
        if let Some(half) = half_extents_from_mesh(ui, self.frame) {
            self.frame_half_extents = half;
        }
        self.frame_half_extents.y = (f64::from(self.frame_half_extents.y) * 2.5) as f32;
        self.control.half_extents = Vector::new(0.174, 0.036, 0.0);
        self.frame_half_extents.x =
            (f64::from(self.frame_half_extents.x) * f64::from(1.1_f32)) as f32;
        self.control.hit_offset = Vector::new(0.002, 0.351, 0.0);
    }

    /// `Update`'s and `UpdateInactive`'s test: the cursor drawn and the
    /// player there without the letterbox (`Update` also asks for the
    /// interface and HUD options).
    fn shown(ui: &mut Ui) -> bool {
        ui.cursor_drawn && ui.services.player_ship() && !ui.services.letterbox_visible()
    }
}

impl Widget for HudManeuvers {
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
    /// `HUD_Maneuvers::HitTest`: the bar's own box, else the tab's.
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
            || part_hit(ui, self.tab, self.tab_half_extents, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `HUD_Maneuvers::Create`: the frame (the frame count 9 and its half
    /// extents), the four buttons at their home offsets, hidden, the tab,
    /// hidden, and its half extents, the cruise button, hidden, the 24 key
    /// commands, the offset (0, 0, -1), the position again, then
    /// `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        // The children are made with the window back in its node, so that
        // they find it as their parent control.
        let maneuvers = std::mem::take(&mut self.maneuvers);
        let mut made = Children::default();
        ui.lend(id, self, |ui| made = Children::create(ui, id, &maneuvers));
        self.maneuvers = maneuvers;
        self.frame = made.frame;
        self.frame_button_count = 9;
        if let Some(half) = made.frame_half_extents {
            self.frame_half_extents = half;
        }
        self.buttons = made.buttons;
        self.tab = made.tab;
        if let Some(half) = made.tab_half_extents {
            self.tab_half_extents = half;
        }
        self.cruise_button = made.cruise_button;
        for event in EVENTS {
            ui.services.register_event(id, event);
        }
        base::set_offset(ui, id, self, Vector::new(0.0, 0.0, -1.0));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        base::set_position(ui, id, &mut self.control, position);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `HUD_Maneuvers::Update`: with the cursor, the interface and HUD
    /// options and the player and without the letterbox, the bar laid out
    /// (`UpdateButtons`), else hidden with its children; then
    /// `Win3D::Update`. The throttle ramp runs with the bar's commands
    /// (`hud::apply_commands`).
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        let shown = ui.services.game_option(OPT_INTERFACE_GROUP) != 0
            && ui.services.game_option(OPT_HUD) != 0
            && Self::shown(ui);
        if shown {
            self.update_buttons(ui);
        } else {
            base::set_hidden_with_children(ui, id, true);
        }
        ui.base_update(id);
    }
    /// `HUD_Maneuvers::UpdateInactive`: shown again with the cursor and
    /// the player and without the letterbox, then `Win3D::UpdateInactive`.
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        if Self::shown(ui) {
            base::set_hidden_with_children(ui, id, false);
        }
        ui.base_update_inactive(id);
    }
    /// `HUD_Maneuvers::Draw`: with the option "autohide_maneuver_bar" only
    /// while the mouse is over the frame or the tab.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if f64::from(ui.services.perf_option(b"autohide_maneuver_bar")) > 0.999 {
            let ray = ui.mouse_ray();
            if !part_hit(ui, self.frame, self.frame_half_extents, ray)
                && !part_hit(ui, self.tab, self.tab_half_extents, ray)
            {
                return;
            }
        }
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `HUD_Maneuvers::SetProperty`: only 0x26 (a button activated), which
    /// waits for the maneuver requests; nothing goes to `WinControl`.
    /// `HUD_Maneuvers::SetProperty`: a maneuver button's click activates
    /// its maneuver (with the player's object); nothing is forwarded.
    fn property(&mut self, ui: &mut Ui, _id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
            && ui.services.player_ship()
            && let Some(i) = self.buttons.iter().position(|&b| b == Some(from))
        {
            self.activate(ui, i);
        }
        0
    }
}

/// `NnMainButtonHasActivePanel`: the NeuroNet bar has an open button
/// (`+0x3a8`).
fn main_button_has_active_panel(ui: &Ui) -> bool {
    ui.find_by_name(b"NN_MainButton")
        .and_then(|b| ui.widget::<crate::neuronet::main_button::NnMainButton>(b))
        .is_some_and(|b| b.open_button.is_some())
}

/// The element (`HUD_Maneuvers`'s `HUDItem` face).
#[derive(Debug)]
pub struct HudManeuversItem {
    pub window: NodeId,
}

impl HudItem for HudManeuversItem {
    fn name(&self) -> &[u8] {
        SECTION
    }
    fn type_name(&self) -> &'static str {
        "class HUD_Maneuvers"
    }
    fn window(&self) -> Option<NodeId> {
        Some(self.window)
    }
}

/// `HUDFACTORY<HUD_Maneuvers>::Create`: the constructor, which reads the
/// section's `maneuver` lines, makes the window (`Create(0, 0)`), names it
/// "HUD_Maneuvers" and sets its fields.
pub fn create(reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let mut maneuvers = Vec::new();
    while reader.read_value() {
        if reader.is_value(b"maneuver") {
            maneuvers.push(Maneuver::read(reader, ui));
        }
    }
    let id = ui.alloc(Some(Box::new(HudManeuvers {
        maneuvers,
        ..HudManeuvers::default()
    })));
    ui.with_widget(id, false, |w, ui| {
        w.create(ui, id, None, &mut Payload::None)
    });
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(NAME));
        n.class_name = Some("HUD_Maneuvers");
    }
    if let Some(m) = ui.widget_mut::<HudManeuvers>(id) {
        m.formation_state = 0;
        m.formation_target = None;
        m.field398 = Vector::new(0.039, 0.039, 0.0);
        m.field3a4 = -1;
        m.field3a8 = -1;
        m.trail_field14 = 0.0;
        m.frame_button_count = 0;
        m.throttle_rate = 0.0;
        m.trail_distance = 100.0;
        m.tab_mesh_reset = 1;
        m.field3c8 = 0x13;
        m.byte3cc = 0;
        m.byte3cd = 0;
    }
    Some(Box::new(HudManeuversItem { window: id }))
}

/// `GetHudManeuvers()->RequestManeuver(id, false)` from outside the bar,
/// applied with the bar's commands; nothing without the bar.
pub fn request(ui: &mut Ui, id: i32) {
    if let Some(bar) = ui
        .find_by_name(NAME)
        .and_then(|n| ui.widget_mut::<HudManeuvers>(n))
    {
        bar.pending
            .push(super::maneuver_input::ManeuverCommand::Request(id));
    }
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::tree::{ACTIVE, VISIBLE};
    use neuron_client::ui::widescreen::Surface;

    use super::*;

    const INI: &str = "[Maneuvers]\n\
        maneuver = FreeFlight, 1254, 1254, interface\\HUD\\MNVR_freeflight.3db, interface\\HUD\\MNVR_freeflight_gray.3db\n\
        other = 1\n\
        maneuver = goto, 3051.9, 3101, a.3db, b.3db\n\
        maneuver = Dock, 993, 3104, c.3db, d.3db\n\
        maneuver = Formation, 995, 3117, e.3db, f.3db\n";

    /// A client with a player ship.
    struct Player;
    impl neuron_client::ui::services::UiServices for Player {
        fn player_ship(&mut self) -> bool {
            true
        }
    }

    fn load() -> (Ui, NodeId) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut reader = IniReader::new();
        assert!(reader.open(b"hud.ini", INI.as_bytes().to_vec()));
        assert!(reader.read_header());
        let item = create(&mut reader, &mut ui).expect("an element");
        assert_eq!(item.name(), b"Maneuvers");
        (ui, item.window().expect("a window"))
    }

    #[test]
    fn the_constructor_reads_the_maneuver_lines() {
        let (ui, id) = load();
        let m = ui.widget::<HudManeuvers>(id).unwrap();
        let rows: Vec<_> = m
            .maneuvers
            .iter()
            .map(|m| {
                (
                    m.name.as_slice(),
                    m.tooltip_ids,
                    m.ids2,
                    m.command,
                    m.behavior_id,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (&b"FreeFlight"[..], 1254, 1254, 0xc6, 0x13),
                (&b"goto"[..], 3051, 3101, 0x7a, 2),
                (&b"Dock"[..], 993, 3104, 0x79, 7),
                (&b"Formation"[..], 995, 3117, 0x7f, 10),
            ]
        );
        assert_eq!(m.maneuvers[1].gray_mesh, b"b.3db");
        assert_eq!(m.frame_button_count, 0);
        assert_eq!(m.trail_distance, 100.0);
        assert_eq!(m.field3c8, 0x13);
    }

    #[test]
    fn create_makes_the_frame_buttons_tab_and_cruise_button() {
        let (ui, id) = load();
        let node = ui.node(id).unwrap();
        assert_eq!(node.name(), NAME);
        assert_eq!(node.class_name, Some("HUD_Maneuvers"));
        let names: Vec<_> = ui
            .children(id)
            .into_iter()
            .map(|c| String::from_utf8_lossy(ui.node(c).unwrap().name()).into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "ManeuverFrame",
                "ManeuverButton0",
                "ManeuverButton1",
                "ManeuverButton2",
                "ManeuverButton3",
                "ManeuverTab",
                "ManeuverCruiseButton",
            ]
        );
        let m = ui.widget::<HudManeuvers>(id).unwrap();
        assert_eq!(m.control.offset, Vector::new(0.0, 0.0, -1.0));
        let b1 = ui.win_control(m.buttons[1].unwrap()).unwrap();
        assert_eq!(b1.home_offset, Vector::new(-0.12, 0.231, 0.015));
        assert_eq!(b1.mesh_path, b"a.3db");
        let frame = ui.node(m.frame.unwrap()).unwrap();
        assert!(frame.is(VISIBLE));
        assert!(!ui.node(m.tab.unwrap()).unwrap().is(VISIBLE));
    }

    #[test]
    fn update_hides_the_bar_without_a_player_and_shows_it_with_one() {
        let (mut ui, id) = load();
        ui.update_node(id);
        let frame = ui.widget::<HudManeuvers>(id).unwrap().frame.unwrap();
        assert!(!ui.node(id).unwrap().is(ACTIVE | VISIBLE));
        assert!(!ui.node(frame).unwrap().is(VISIBLE));
        // Inactive now: `UpdateInactive` shows it once there is a player.
        ui.update_node(id);
        assert!(!ui.node(id).unwrap().is(VISIBLE));
        ui.services = Box::new(Player);
        ui.update_node(id);
        assert!(ui.node(id).unwrap().is(VISIBLE));
        assert!(ui.node(frame).unwrap().is(VISIBLE));
    }

    /// FreeFlight current, Goto available, Dock and Formation refused.
    fn free_flight() -> ManeuverFlight {
        ManeuverFlight {
            behavior: 0x13,
            skipped: vec![7, 10],
            ..ManeuverFlight::default()
        }
    }

    #[test]
    fn update_lays_the_bar_out_over_the_flight() {
        let (mut ui, id) = load();
        ui.services = Box::new(Player);
        ui.cursor_drawn = true;
        // Hidden by the first update without a ship's state, shown by the
        // inactive one; then laid out.
        ui.update_node(id);
        ui.update_node(id);
        set_flight(&mut ui, id, Some(free_flight()));
        ui.update_node(id);
        let m = ui.widget::<HudManeuvers>(id).unwrap();
        let (buttons, frame, tab, cruise) = (m.buttons, m.frame, m.tab, m.cruise_button);
        assert_eq!(m.frame_button_count, 4);
        assert_eq!(m.control.half_extents, Vector::new(0.174, 0.036, 0.0));
        assert_eq!(m.control.hit_offset, Vector::new(0.002, 0.351, 0.0));
        // The last available button in the order 0, 2, 1, 3 is Goto.
        let selected: Vec<bool> = m.maneuvers.iter().map(|m| m.selected).collect();
        assert_eq!(selected, [false, true, false, false]);
        let frame = ui.win_control(frame.unwrap()).unwrap();
        assert_eq!(frame.mesh_path, b"Interface\\HUD\\HUD_maneuverbox5.cmp");
        // Four buttons from -0.06, 0.04 apart; the current (FreeFlight)
        // and the refused ones gray.
        let rows: Vec<_> = buttons
            .iter()
            .map(|b| {
                let c = ui.win_control(b.unwrap()).unwrap();
                (c.offset, c.mesh_path.clone())
            })
            .collect();
        let x = |v: f64| v as f32;
        assert_eq!(rows[0].0, Vector::new(-0.06, 0.1777, 0.5));
        assert_eq!(rows[1].0.x, x(f64::from(-0.06_f32) + f64::from(0.04_f32)));
        assert_eq!(rows[0].1, b"interface\\HUD\\MNVR_freeflight_gray.3db");
        assert_eq!(rows[1].1, b"a.3db");
        assert_eq!(rows[2].1, b"d.3db");
        assert_eq!(rows[3].1, b"f.3db");
        for b in buttons {
            assert!(ui.node(b.unwrap()).unwrap().is(VISIBLE));
        }
        // The tab and the cruise button under FreeFlight's button.
        let tab = ui.win_control(tab.unwrap()).unwrap();
        assert_eq!(tab.offset, Vector::new(-0.12, 0.294, -1.0));
        let cruise = ui.win_control(cruise.unwrap()).unwrap();
        assert_eq!(cruise.offset, Vector::new(-0.12, 0.297, 0.0));
    }

    #[test]
    fn the_tab_hides_away_from_the_tabbed_behaviours_and_moves_with_goto() {
        let (mut ui, id) = load();
        ui.services = Box::new(Player);
        ui.cursor_drawn = true;
        ui.update_node(id);
        ui.update_node(id);
        set_flight(
            &mut ui,
            id,
            Some(ManeuverFlight {
                behavior: 1,
                ..free_flight()
            }),
        );
        ui.update_node(id);
        let m = ui.widget::<HudManeuvers>(id).unwrap();
        let (tab, cruise, buttons) = (m.tab.unwrap(), m.cruise_button.unwrap(), m.buttons);
        assert!(!ui.node(tab).unwrap().is(VISIBLE));
        assert!(!ui.node(cruise).unwrap().is(VISIBLE));
        set_flight(
            &mut ui,
            id,
            Some(ManeuverFlight {
                behavior: 2,
                skipped: vec![],
                ..free_flight()
            }),
        );
        ui.update_node(id);
        let goto = ui.win_control(buttons[1].unwrap()).unwrap().offset.x;
        let tab = ui.win_control(tab).unwrap().offset;
        assert_eq!(tab.x, (f64::from(goto) + f64::from(goto)) as f32);
        // Goto is current, so its button is gray.
        let goto_mesh = &ui.win_control(buttons[1].unwrap()).unwrap().mesh_path;
        assert_eq!(goto_mesh, b"b.3db");
    }

    /// A strafe key's release keeps the burst of the first strafe key
    /// still held (`KeyMapIsCommandHeld(0x85..0x88)`), else stops it
    /// (`hud_maneuvers.cpp:370-401`).
    #[test]
    fn a_strafe_release_keeps_a_held_strafe_key() {
        use crate::hud::maneuver_input::ManeuverCommand as C;
        let (mut ui, id) = load();
        ui.services = Box::new(Player);
        ui.cursor_drawn = true;
        ui.widget_mut::<HudManeuvers>(id).unwrap().flight = Some(ManeuverFlight {
            behavior: 0x13,
            ..ManeuverFlight::default()
        });
        let release = |ui: &mut Ui, msg: u32, strafe_held: [bool; 4]| {
            let gates = crate::hud::EventGates {
                player_ship: true,
                strafe_held,
                ..crate::hud::EventGates::default()
            };
            ui.with_widget(id, false, |w, ui| {
                w.as_any_mut()
                    .downcast_mut::<HudManeuvers>()
                    .is_some_and(|m| m.on_event(ui, msg, gates))
            })
        };
        assert!(release(&mut ui, 0x85, [false, true, false, false]));
        assert!(release(&mut ui, 0x86, [false, false, true, true]));
        assert!(release(&mut ui, 0x87, [false; 4]));
        let m = ui.widget_mut::<HudManeuvers>(id).unwrap();
        assert_eq!(
            std::mem::take(&mut m.pending),
            [C::StrafeBurst(2), C::StrafeBurst(3), C::StrafeBurst(0)]
        );
    }

    #[test]
    fn the_commands_wait_for_the_client() {
        use crate::hud::maneuver_input::ManeuverCommand as C;
        let (mut ui, id) = load();
        ui.services = Box::new(Player);
        ui.cursor_drawn = true;
        let gates = |down: bool| crate::hud::EventGates {
            mouse_pick_blocked: false,
            player_ship: true,
            key_down: down,
            wheel: 0,
            strafe_held: [false; 4],
        };
        let on_event = |ui: &mut Ui, msg: u32, g| {
            ui.with_widget(id, false, |w, ui| {
                w.as_any_mut()
                    .downcast_mut::<HudManeuvers>()
                    .is_some_and(|m| m.on_event(ui, msg, g))
            })
        };
        // Without the ship's flight only the brake key's release.
        assert!(!on_event(&mut ui, 0x45, gates(true)));
        assert!(on_event(&mut ui, 0x78, gates(false)));
        ui.widget_mut::<HudManeuvers>(id).unwrap().flight = Some(ManeuverFlight {
            behavior: 0x13,
            ..ManeuverFlight::default()
        });
        for (msg, down) in [
            (0x45, true),
            (0x79, true),
            (0xc6, true),
            (0x86, true),
            (0x86, false),
            (0x0f, true),
        ] {
            assert!(on_event(&mut ui, msg, gates(down)), "{msg:#x}");
        }
        // The ramp keys set the rate.
        assert!(on_event(&mut ui, 0x44, gates(true)));
        let m = ui.widget_mut::<HudManeuvers>(id).unwrap();
        assert_eq!(m.throttle_rate, -1.0);
        // Dock is the third line, FreeFlight the first; USER_CANCEL in free
        // flight without cruise queues nothing.
        assert_eq!(
            std::mem::take(&mut m.pending),
            [
                C::BrakeReverse(false),
                C::ToggleCruise,
                C::Activate(2),
                C::Activate(0),
                C::StrafeBurst(2),
                C::StrafeBurst(0),
                C::StopCruise,
            ]
        );
        // The wheel (event 4) steps the throttle by its delta's sign.
        for wheel in [-1, 2] {
            let g = crate::hud::EventGates {
                wheel,
                strafe_held: [false; 4],
                ..gates(true)
            };
            assert!(on_event(&mut ui, 0x04, g));
        }
        assert_eq!(
            std::mem::take(&mut ui.widget_mut::<HudManeuvers>(id).unwrap().pending),
            [C::ThrottleStep(-1), C::ThrottleStep(2)]
        );
        // The keys' ids are the keymap's.
        assert_eq!(crate::keymap::nickname_id(b"USER_MANEUVER_DOCK"), 0x79);
        assert!(!on_event(&mut ui, 0x1234, gates(true)));
        // USER_CANCEL in the turret view (not the rear view) leaves it
        // (`HudPostCommand(0xbf, 0)`) and queues nothing more.
        let status = ui.alloc(Some(Box::new(crate::hud::status::HudStatus::default())));
        ui.register(status);
        ui.widget_mut::<crate::hud::status::HudStatus>(status)
            .unwrap()
            .state
            .turret_view = true;
        assert!(on_event(&mut ui, 0x0f, gates(true)));
        let mut posted = Vec::new();
        ui.drain_requests(&mut |_, request| {
            if let Ok(p) = request.downcast::<neuron_client::ui::tree::PostedCommand>() {
                posted.push(p.command);
            }
        });
        assert_eq!(posted, [0xbf]);
        assert!(ui.widget::<HudManeuvers>(id).unwrap().pending.is_empty());
        // With the rear view up too, the cancel goes on as before.
        ui.widget_mut::<crate::hud::status::HudStatus>(status)
            .unwrap()
            .state
            .rear_view = true;
        assert!(on_event(&mut ui, 0x0f, gates(true)));
        assert_eq!(ui.pending_requests(), 0);
    }
}
