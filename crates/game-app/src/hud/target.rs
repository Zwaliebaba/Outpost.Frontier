//! `HUD_Target` (`hud_target_panel.cpp`, the `[Target]` section of
//! `hud.ini`, the reference's `HudTarget` over `HUD_Target_Base` of
//! `hud_target.cpp`): the target panel at the bottom left, collapsed to a
//! row of buttons or open on the contact list (mode 0), the target view
//! (mode 1) or the formation list (mode 2).
//!
//! The port so far: the construction (`HudTarget::HudTarget` and
//! `Create`), the window's update (`HudTarget::Update` with
//! `HUD_Target_Base::Update`) with the open and close animations (the
//! `ButtonMover` and `ButtonScaler` faces, `Slot12`, `Slot13`,
//! `OnMoveFinished`, `OnScaleFinished`, `UpdateButtons`,
//! `UpdateTradeButton`), the toggle and close clicks, `GetMode`, the mode
//! commands and the clear (`OnEvent`), and the view of the player ship's
//! target (a [`TargetView`] read from single player's shared world,
//! [`super::target_view`]): `SetViewObject` with `Slot16`, the names in
//! the two labels (`Slot15`, the caption of [`super::caption`]) and the
//! view's buttons (the sub-target arrows, the rank line, the scan, tractor,
//! comm and request group buttons), single player's formation (the
//! formation button for a player's ship in formation or with followers,
//! [`crate::player_behavior::formation_available`]), the trade button's
//! test (`UpdateTradeButton`), the game session flags (bit 1, the panel
//! open: read from the client's word, written through the interface's
//! services, `SetGameSessionFlags` with the server's `SetInterfaceState`,
//! [`crate::session_flags`]), the sub-target tool tip
//! (`UpdateSubTargetToolTip`, [`tool_tip`]) over `PickSubTarget`'s ray
//! through the view camera at the view object's parts ([`pick`]), the
//! camera the target view's draw (`Slot14`) points with `SetupViewCamera`
//! ([`view_camera`]), and the update's clear of a cloaked target or one
//! beyond 10 km. Still to come (divergence D1125): the target view's 3D
//! draw itself (the wire sphere, the part cache, the scan sweep and the
//! sub-target's bracket) and with it the rank line's text.

use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, create_button_control, create_static_control,
    create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::immediate::{Immediate, capability};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_client::ui::widescreen::Anchor;
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};

use super::HudItem;
use super::button_mover::{ButtonMover, ButtonScaler};

pub mod part_cache;
pub mod pick;
pub mod tool_tip;
pub mod view_camera;
pub mod view_draw;

/// `GetGameOption` 0xb (`SHIP WIRES`): the target view is drawn.
const OPT_SHIP_WIRES: u32 = 0x0b;
/// `GetGameOption` 0xc (`TARGET WINDOW LOCK`): the view's fixed orbit.
const OPT_TARGET_WINDOW_LOCK: u32 = 0x0c;

/// The factory's section and the element's name.
pub const SECTION: &[u8] = b"Target";
/// The window's name and class name.
pub const NAME: &[u8] = b"HUD_Target";
/// The events the constructor registers, in its order.
pub const EVENTS: [u32; 16] = [
    0x5f, 0x21, 0x22, 0xcc, 0x54, 0x58, 0x59, 0x8b, 0x24, 0x25, 0x26, 0xbb, 0xc9, 0xca, 0x23, 0x8a,
];
/// `SUBOBJ_ID_NONE`.
pub const SUBOBJ_ID_NONE: u16 = game_sim::equip::SUBOBJ_ID_NONE;

/// `kAnimSeconds`.
const ANIM_SECONDS: f32 = 0.3;
/// `kScaleSmall`.
const SCALE_SMALL: f32 = 0.1;
/// The toggle's open spot (`kToggleOpen`).
const TOGGLE_OPEN: [f32; 3] = [-0.375, -0.27, 0.0];
/// The bottom row's y (`kRowY`) and the y it drops to (`kRowLoweredY`).
const ROW_Y: f32 = -0.37;
const ROW_LOWERED_Y: f32 = -0.4;
/// The bottom row's x and z, in `Slot12`'s order.
const ROW_X: [f32; 8] = [
    -0.479, -0.411, -0.411, -0.445, -0.445, -0.343, -0.377, -0.4105,
];
const ROW_Z: [f32; 8] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0];
/// The y of the buttons on the open panel (`OnScaleFinished`).
const TOP_Y: f32 = -0.171;
/// `HomePosition`, the toggle's rest spot.
const HOME: [f32; 3] = [-0.296, -0.367, 0.0];

fn v([x, y, z]: [f32; 3]) -> Vector {
    Vector::new(x, y, z)
}

fn show(ui: &mut Ui, id: Option<NodeId>) {
    if let Some(n) = id.and_then(|id| ui.node_mut(id)) {
        n.flags |= ACTIVE | VISIBLE;
    }
}

fn clear(ui: &mut Ui, id: Option<NodeId>) {
    if let Some(n) = id.and_then(|id| ui.node_mut(id)) {
        n.flags &= !(ACTIVE | VISIBLE);
    }
}

/// `SetProperty(1, hide, 0)`.
fn hide(ui: &mut Ui, id: Option<NodeId>, hide: bool) {
    if let Some(id) = id {
        ui.property(id, Property::Hidden(hide));
    }
}

/// `SetProperty(msg, a, b)` of a message the port has no variant for.
fn other(ui: &mut Ui, id: Option<NodeId>, msg: i32, a: usize, b: usize) {
    if let Some(id) = id {
        ui.property(id, Property::Other(msg, a, b));
    }
}

/// `SetPos`: `SetProperty(6, pos, 0)`.
fn set_pos(ui: &mut Ui, id: Option<NodeId>, x: f32, y: f32, z: f32) {
    if let Some(id) = id {
        ui.property(id, Property::Offset(Vector::new(x, y, z)));
    }
}

/// The children `Create` makes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Controls {
    /// `ViewPanel`, "TargetBackground".
    pub view_panel: Option<NodeId>,
    /// "TargetMinimizedFrame".
    pub minimized_frame: Option<NodeId>,
    /// `ToggleButton`, "HudTargetOpen".
    pub toggle_button: Option<NodeId>,
    /// "TargetShipName".
    pub ship_name: Option<NodeId>,
    /// "SubtargetName".
    pub subtarget_name: Option<NodeId>,
    /// "TargetPreviousButton".
    pub previous_button: Option<NodeId>,
    /// "TargetNextButton".
    pub next_button: Option<NodeId>,
    /// "TargetScanButton".
    pub scan_button: Option<NodeId>,
    /// "TargetTractorButton".
    pub tractor_button: Option<NodeId>,
    /// "TargetCommButton".
    pub comm_button: Option<NodeId>,
    /// "TargetRequestGroupButton".
    pub request_group_button: Option<NodeId>,
    /// "TargetTradeButton".
    pub trade_button: Option<NodeId>,
    /// "TargetCloseButton".
    pub close_button: Option<NodeId>,
    /// "SwitchToContactList".
    pub contact_list_button: Option<NodeId>,
    /// "SwitchToTarget".
    pub target_button: Option<NodeId>,
    /// "NextEnemyButton".
    pub next_enemy_button: Option<NodeId>,
    /// "FormationList".
    pub formation_button: Option<NodeId>,
    /// "TargetRankText".
    pub rank_text: Option<NodeId>,
}

/// `Win3DApplyCameraPerspective`: the camera's far and near planes,
/// aspect and vertical angle as the layer's perspective.
fn apply_camera_perspective(imm: &mut dyn Immediate, camera: &neuron_client::ui::camera::Camera) {
    imm.set_perspective(camera.fov_y_deg, camera.aspect, camera.z_near, camera.z_far);
}

/// `FHudSubTargetFlash::Duration`.
const FLASH_SECONDS: f32 = view_draw::FLASH_DURATION;

/// `RebuildSubTargets`' count.
fn sub_target_total(view: &TargetView) -> i32 {
    i32::try_from(view.sub_targets.len()).unwrap_or(i32::MAX)
}

/// An enemy command of `HudTarget::OnEvent`: the target it picks
/// (`CShip::next_enemy`, `previous_enemy`, `PickNextTarget`) goes to
/// `SetTargetWithGuns` without a sub-target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnemyCommand {
    /// 0x24, `USER_NEXT_ENEMY`.
    Next,
    /// 0x25, `USER_PREV_ENEMY`.
    Previous,
    /// 0x26, `USER_CLOSEST_ENEMY`.
    Closest,
}

/// The window (`HUD_Target`'s `WinControl` face, with the state of its
/// `HUD_Target_Base`, `ButtonMover` and `ButtonScaler` faces).
#[derive(Default)]
pub struct HudTarget {
    pub control: WinControl,
    pub c: Controls,
    /// `ButtonMover` (`+0x364`).
    pub mover: ButtonMover,
    /// `ButtonScaler` (`+0x4e0`).
    pub scaler: ButtonScaler,
    /// `SubTargetId` (`+0x3b4`): the sub-target under the mouse.
    pub sub_target_id: u16,
    /// `SubTargetFlash` (`FHudSubTargetFlash`): the flashing sub-target
    /// (`SubId`, the player ship's) and its flash's timer.
    pub flash_sub_id: u16,
    pub flash_timer: f32,
    /// `HitCenter` (`+0x4b4`), `HitHalfWidth`, `HitHalfHeight`.
    pub hit_center: Vector,
    pub hit_half_width: f32,
    pub hit_half_height: f32,
    /// `bExpanded` (`+0x4d0`).
    pub expanded: bool,
    /// `HomePosition` (`+0x4d4`).
    pub home_position: Vector,
    /// `LabelRefreshTimer` (`+0x558`).
    pub label_refresh_timer: f32,
    /// `bHadViewObject`.
    pub had_view_object: bool,
    /// The player's ship's target as the client last handed it
    /// ([`set_player_target`]): `None` without the player's ship
    /// (`HUDItem::Target` empty), `Some(None)` without a target.
    pub player_target: Option<Option<TargetView>>,
    /// `ViewObject`: the id of the object the panel views.
    pub view_id: Option<u32>,
    /// `SubTargetCount`, `SubTargetCursor`.
    pub sub_target_count: i32,
    pub sub_target_cursor: i32,
    /// The sub-target the panel's sub-target command picked (the view's
    /// id, the key), for the client to send as the ship's command 0x1c
    /// (`SpaceSendCommand`, `hud::apply_commands`).
    pub pending_sub_target: Option<(u32, u16)>,
    /// The view object the comm button hails, for the client to send
    /// (`IServer::Hail`, `hud::apply_panel_commands`).
    pub pending_hail: Option<u32>,
    /// `bScannerOpen`.
    pub scanner_open: bool,
    /// The scan sweep's state (`DrawScanSweep`).
    pub sweep: view_draw::ScanSweep,
    /// `PartCache` (`+0x3a0`): the view's coloured wireframe.
    pub part_cache: part_cache::PartCache,
    /// `Mode` (`+0x648`): 0 contact list, 1 target, 2 formation.
    pub mode: i32,
    /// `ShownMode`.
    pub shown_mode: i32,
    /// `bFormationAvailable`.
    pub formation_available: bool,
    /// `ShownRank`, `Rank`.
    pub shown_rank: f32,
    pub rank: f32,
    /// `bClearPlayerTarget`: the view object was hostile when it became the
    /// view; without a view object then, the closest enemy is to be
    /// targeted.
    pub clear_player_target: bool,
    /// `USER_CLEAR_TARGET` asked the player's target cleared, for the
    /// client to apply (`hud::apply_commands`).
    pub pending_clear: bool,
    /// The enemy command the panel took (`USER_NEXT_ENEMY`,
    /// `USER_PREV_ENEMY`, `USER_CLOSEST_ENEMY`), for the client to apply
    /// to the player's ship (`hud::apply_commands`).
    pub pending_enemy: Option<EnemyCommand>,
    /// `USER_SCAN_CARGO` asked the player's target scanned
    /// (`OpenScanner`), for the client to apply (`hud::apply_commands`).
    pub pending_scan: bool,
    /// `USER_TRACTOR_BEAM` asked the ship's tractor on the ship's target
    /// (`RequestTractor`), for the client to apply (`hud::apply_commands`).
    pub pending_tractor: bool,
    /// `USER_GROUP_INVITE` asked the owner of the ship's target invited to
    /// the player's group, for the client to send (`hud::apply_commands`).
    pub pending_invite: bool,
    /// `USER_TRADE_REQUEST` asked the owner of the ship's target for a
    /// trade, for the client to send.
    pub pending_trade: bool,
    /// The view changed or the target left the trade's range: a trade asked
    /// for or open is given up by the client (`WithdrawTrade`).
    pub withdraw_trade: bool,
    /// `USER_FIRE_FORWARD` asked every active launcher fired along its
    /// barrels (`IObjAffect` slot 13 without a list or a point), for the
    /// client to fire (`hud::apply_commands`, D1287).
    pub pending_fire_forward: bool,
    /// `bFirstUpdate`.
    pub first_update: bool,
    /// The client's game session flags as the client last handed them
    /// (`TestGameSessionFlags`, [`set_client_state`]; 3, the reference's
    /// first word, until then), with the panel's own writes.
    pub session_flags: u32,
    /// Single player's formation test of the player's ship
    /// ([`crate::player_behavior::formation_available`]), handed by the
    /// client each frame.
    pub player_formation: bool,
    /// `GetPlayerConnectionId`, for the trade button's test.
    pub connection_id: u32,
    /// `bSubTargetPickEnabled` (`+0x4b0`): set by `SetupViewCamera`, which
    /// the target view's draw (`Slot14`) runs; until then `PickSubTarget`
    /// answers nothing.
    pub sub_target_pick_enabled: bool,
    /// `ViewCamera` (`+0x3b8`), pointed at the view object by
    /// `SetupViewCamera`.
    pub view_camera: neuron_client::ui::camera::Camera,
    /// `ViewCenter` and `ViewRadius` (`+0x38c`, `+0x388`), set by
    /// `SetViewObject` from the view object's instance bounds.
    pub view_center: Vector,
    pub view_radius: f32,
    /// The update's clear of the player's target (`ClearTargetOf`): the
    /// id of the target found cloaked or beyond 10 km, for the client to
    /// clear when it is still the ship's target (`hud::apply_commands`).
    pub pending_lost_clear: Option<u32>,
    /// The update found the hostile target gone (`HudPostCommand(0x26, 0)`):
    /// the closest enemy to be targeted, with UI sound
    /// [`TARGET_CHANGE_SOUND`] when there is one (`hud::apply_commands`,
    /// after the clear).
    pub pending_replacement: bool,
}

/// `ui_target_change`: the closest enemy took a lost one's place.
pub const TARGET_CHANGE_SOUND: u32 = 0x23;

/// The static controls' arguments (`0, 0, 0, 1, 0, 0, 1, 0, 0, 0`): no
/// wire render and no clear render.
fn statics(offset: [f32; 3]) -> StaticInit<'static> {
    StaticInit {
        offset: v(offset),
        no_wire_render: true,
        no_clear_render: true,
        ..StaticInit::default()
    }
}

/// A button of the panel: no second mesh, no key command, no hardpoint,
/// `0, 1, 0, 0` (an action button), the tool tip, no second tool tip and
/// the command.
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
    command: i32,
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
            command,
            ..ButtonInit::default()
        },
    )
}

/// A label of the panel in "HudSmall", anchored at its corner.
fn label(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    position: [f32; 3],
    width: f32,
    tooltip: i32,
) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(b"HudSmall"),
            position: v(position),
            width,
            height: 0.03,
            ids: 0,
            justification: 1,
            tooltip,
            corner_anchor: true,
            ..TextInit::default()
        },
    )
}

/// The label's home offset (`HomeOffset`, the rest spot `Slot15` puts it
/// back to).
fn set_home_offset(ui: &mut Ui, id: Option<NodeId>, offset: [f32; 3]) {
    if let Some(t) = id.and_then(|id| ui.widget_mut::<TextControlWidget>(id)) {
        t.text.control.home_offset = v(offset);
    }
}

impl Controls {
    /// `HudTarget::Create`'s children, in its order. The hit box of the
    /// collapsed panel is set between the two frames and the toggle.
    fn create(ui: &mut Ui, id: NodeId, home: Vector) -> Self {
        let mut c = Controls {
            view_panel: create_static_control(
                ui,
                id,
                b"TargetBackground",
                Some(b"Interface\\hud\\HUD_target.cmp"),
                &statics([-0.3405, -0.243, -0.91]),
            ),
            minimized_frame: create_static_control(
                ui,
                id,
                b"TargetMinimizedFrame",
                Some(b"Interface\\hud\\HUD_target_min.cmp"),
                &statics([-0.4105, -0.37, -1.0]),
            ),
            ..Controls::default()
        };
        let toggle_half = Vector::new(0.02, 0.02, 0.0);
        c.toggle_button = button(
            ui,
            id,
            b"HudTargetOpen",
            b"interface\\hud\\hud_ShipTarget.3db",
            b"ui_window_open",
            home,
            toggle_half,
            0x3fe,
            0,
        );
        other(ui, c.toggle_button, 0x36, 1, 0);

        let ship_name_pos = [-0.488, -0.2, 0.0];
        c.ship_name = label(ui, id, b"TargetShipName", ship_name_pos, 0.205, 0);
        other(ui, c.ship_name, 0x50, 1, 0x14);
        set_home_offset(ui, c.ship_name, ship_name_pos);
        let sub_name_pos = [-0.488, -0.218, 0.0];
        c.subtarget_name = label(ui, id, b"SubtargetName", sub_name_pos, 0.205, 0);
        other(ui, c.subtarget_name, 0x50, 1, 0x14);
        set_home_offset(ui, c.subtarget_name, sub_name_pos);

        let small = Vector::new(0.014, 0.014, 0.0);
        let item = b"ui_item_select".as_slice();
        let select = b"ui_select_item".as_slice();
        let pos = |x: f32, y: f32, z: f32| Vector::new(x, y, z);
        c.previous_button = button(
            ui,
            id,
            b"TargetPreviousButton",
            b"interface\\hud\\HUD_previoussub.3db",
            item,
            pos(-0.262, -0.237, 0.0),
            small,
            0x420,
            0,
        );
        c.next_button = button(
            ui,
            id,
            b"TargetNextButton",
            b"interface\\hud\\HUD_nextsub.3db",
            item,
            pos(-0.262, -0.268, 0.0),
            small,
            0x41f,
            0,
        );
        let scan = pos(-0.411, -0.37, 0.0);
        c.scan_button = button(
            ui,
            id,
            b"TargetScanButton",
            b"interface\\hud\\HUD_scanshipinactive.3db",
            item,
            scan,
            small,
            0x440,
            0x8a,
        );
        c.tractor_button = button(
            ui,
            id,
            b"TargetTractorButton",
            b"interface\\hud\\HUD_tractorbeam2.3db",
            item,
            scan,
            small,
            0xbc2,
            0x8b,
        );
        let comm = pos(-0.445, -0.37, 0.0);
        c.comm_button = button(
            ui,
            id,
            b"TargetCommButton",
            b"interface\\hud\\HUD_communication.3db",
            item,
            comm,
            small,
            0x3fd,
            0,
        );
        c.request_group_button = button(
            ui,
            id,
            b"TargetRequestGroupButton",
            b"interface\\hud\\HUD_grouprequest.3db",
            item,
            comm,
            small,
            0x621,
            0,
        );
        c.trade_button = button(
            ui,
            id,
            b"TargetTradeButton",
            b"interface\\hud\\HUD_trade.3db",
            item,
            pos(-0.202, -0.37, 0.0),
            small,
            0xbc3,
            0,
        );
        c.close_button = button(
            ui,
            id,
            b"TargetCloseButton",
            b"interface\\NeuroNet\\Inventory\\x.3db",
            select,
            pos(-0.386, -0.308, -0.5),
            small,
            0x409,
            0,
        );
        c.contact_list_button = button(
            ui,
            id,
            b"SwitchToContactList",
            b"interface\\hud\\HUD_contactlist.3db",
            select,
            pos(-0.343, -0.37, 0.0),
            small,
            0x448,
            0x54,
        );
        c.target_button = button(
            ui,
            id,
            b"SwitchToTarget",
            b"interface\\HUD\\HUD_targetedobject.3db",
            select,
            pos(-0.377, -0.37, 0.0),
            small,
            0x5ff,
            0x58,
        );
        c.next_enemy_button = button(
            ui,
            id,
            b"NextEnemyButton",
            b"interface\\HUD\\HUD_nextenemy.3db",
            select,
            pos(-0.479, -0.37, 0.0),
            small,
            0x3e2,
            0x26,
        );
        c.formation_button = button(
            ui,
            id,
            b"FormationList",
            b"interface\\HUD\\HUD_formation.3db",
            select,
            pos(-0.278, -0.37, 0.0),
            small,
            0x60c,
            0x59,
        );
        hide(ui, c.formation_button, true);
        c.rank_text = create_text_control(
            ui,
            id,
            b"TargetRankText",
            &TextInit {
                style: Some(b"HudSmall"),
                position: Vector::new(-0.49, -0.361, 0.0),
                width: 0.228,
                height: 0.03,
                ids: 0,
                justification: 1,
                tooltip: 0x574,
                corner_anchor: true,
                ..TextInit::default()
            },
        );
        c
    }
}

/// What the panel reads of the object it views (`ViewObject`), read by
/// the client from its objects and the world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TargetView {
    /// `get_id`.
    pub id: u32,
    /// What the information window shows of it (`NnHelp::ShowObjectInfo`).
    pub info: crate::neuronet::help::ObjectInfo,
    /// What its caption reads.
    pub caption: super::caption::CaptionObject,
    /// The player's system, for the location line.
    pub system: Option<super::caption::CaptionSystem>,
    /// `HudIsUnvisitedSolar`.
    pub unvisited: bool,
    /// A ship (class 0x503), and a player's (`bIsPlayer`).
    pub ship: bool,
    pub player_ship: bool,
    /// Loot (class 0x803).
    pub loot: bool,
    /// The player ship's sub-target (`get_sub_target`).
    pub sub_target: u16,
    /// `RebuildSubTargets`: the keys of its collision groups and connected
    /// attached equipment with a name, in the map's order.
    pub sub_targets: Vec<u16>,
    /// `GetSubTargetName`'s string id for the flashing sub-target (its
    /// collision group's type, else its part's name), 0 for none.
    pub sub_target_name: u32,
    /// `HudReputationColor(player's ship, view)`, the labels' colour.
    pub reputation: u32,
    /// `CShip::get_group_name` of a ship: its group name, else its
    /// faction's name (0 for none).
    pub group_name: u32,
    /// `get_toughness` of a ship.
    pub toughness: f32,
    /// The distance to the player, and the player's cargo scan range
    /// (`None` without a scanner).
    pub distance: f32,
    pub cargo_scan_range: Option<f32>,
    /// A ship cloaked to at least 1 (`CloakPercent`).
    pub cloaked: bool,
    /// More than 10 km from the player's ship (the squared distance above
    /// `kFarTargetSquared`).
    pub far: bool,
    /// `SyncPlayerTarget`'s test of the view: the target has no client
    /// object (`ClientObjDb_FindObject(id, 0)`; the client removes a done
    /// object at once, so "gone" covers the reference's done flag).
    pub lost: bool,
    /// Its attitude towards the player's ship is hostile
    /// (`GetAttitudeClass(player, view) == -1`).
    pub hostile: bool,
    /// What the view camera and the sub-target pick read.
    pub geometry: view_camera::ViewGeometry,
}

/// `HudPostCommand(0xcc, 0)`, which the reference makes as it gives the
/// player's ship a target: the panel's next update writes its names anew,
/// which otherwise it does once a second. Not while the mouse pick is
/// blocked, as the panel's handler then takes no command.
pub fn refresh_labels(ui: &mut Ui) {
    if super::contact_list::mouse_pick_blocked(ui) {
        return;
    }
    if let Some(t) = ui
        .find_by_name(NAME)
        .and_then(|t| ui.widget_mut::<HudTarget>(t))
    {
        t.label_refresh_timer = 1.0;
    }
}

/// The packets of a `SetTargetWithGuns` the panel hears of.
pub(crate) fn given(
    ui: &mut Ui,
    change: crate::player_target::TargetChange,
) -> Vec<game_sim::protocol::common::SetTarget> {
    if change.post_fire_weapons {
        refresh_labels(ui);
    }
    change.packets
}

/// Hands the panel the player's ship's target for its next update
/// (`None`: no player ship).
pub fn set_player_target(ui: &mut Ui, window: NodeId, target: Option<Option<TargetView>>) {
    if let Some(t) = ui.widget_mut::<HudTarget>(window) {
        t.player_target = target;
    }
}

/// Hands the panel what it reads of the client for its next update: the
/// game session flags, single player's formation test of the player's
/// ship and the player's connection id.
pub fn set_client_state(
    ui: &mut Ui,
    window: NodeId,
    session_flags: u32,
    formation: bool,
    connection_id: u32,
) {
    if let Some(t) = ui.widget_mut::<HudTarget>(window) {
        t.session_flags = session_flags;
        t.player_formation = formation;
        t.connection_id = connection_id;
    }
}

/// `kTradeRange`.
const TRADE_RANGE: f32 = 1500.0;
/// `kScanDefaultDistance`: the trade test's distance without a ship view.
const SCAN_DEFAULT_DISTANCE: f32 = 999_999.0;

impl HudTarget {
    /// `HudTarget::OnEvent` (the `Event::Handler` face), for a player
    /// ship in space (`gates`): the panel's mode commands, the clear and
    /// the enemy commands (applied by the client).
    pub fn on_event(&mut self, ui: &mut Ui, msg: u32, gates: super::EventGates) -> bool {
        if gates.mouse_pick_blocked || !gates.player_ship {
            return false;
        }
        match msg {
            // USER_CONTACT_LIST, USER_FORMATION_LIST: the list mode, the
            // panel opened.
            0x54 | 0x59 => {
                self.mode = if msg == 0x54 { 0 } else { 2 };
                if !self.expanded {
                    self.slot12(ui);
                }
                true
            }
            // USER_TARGET, USER_MINIMIZE_HUD (`HUD_Core` sends it): the
            // panel toggled.
            0x5f | 0x6d => {
                self.slot12(ui);
                true
            }
            // USER_SWITCH_TO_TARGET: the target view, the panel opened.
            0x58 => {
                self.mode = 1;
                if !self.expanded {
                    self.slot12(ui);
                }
                self.label_refresh_timer = 1.0;
                true
            }
            // USER_NEXT_SUBTARGET, USER_PREV_SUBTARGET: the next or
            // previous sub-target picked (sent by the client), the labels
            // written again.
            0x21 | 0x22 => {
                self.step_sub_target(ui, msg == 0x21);
                true
            }
            // The enemy commands: the picked enemy targeted (applied by
            // the client, `SetTargetWithGuns`).
            0x24..=0x26 => {
                self.pending_enemy = Some(match msg {
                    0x24 => EnemyCommand::Next,
                    0x25 => EnemyCommand::Previous,
                    _ => EnemyCommand::Closest,
                });
                true
            }
            // USER_CLEAR_TARGET: the player's target cleared (applied by
            // the client, `ClearTargetOf`); the event goes on.
            0x23 => {
                self.pending_clear = true;
                self.clear_player_target = false;
                false
            }
            // USER_SCAN_CARGO: the labels refreshed; an open scanner is
            // closed (its slot 23's 0xEF02), otherwise the target scanned
            // (`OpenScanner`, applied by the client).
            0x8a => {
                self.label_refresh_timer = 1.0;
                match ui.find_by_name(crate::neuronet::scanner::CLASS) {
                    Some(scanner) => {
                        crate::neuronet::scanner::close(ui, scanner);
                    }
                    None => self.pending_scan = true,
                }
                true
            }
            // USER_TRACTOR_BEAM: the ship's tractor on its target
            // (applied by the client, `RequestTractor`).
            0x8b => {
                self.pending_tractor = true;
                true
            }
            // The group invite: the target's owner invited (sent by the
            // client, `NnGroupSendWireMessage`).
            0xc9 => {
                self.pending_invite = true;
                true
            }
            // The trade request: the target's owner asked (sent by the
            // client, `IServer::RequestTrade`).
            0xca => {
                self.pending_trade = true;
                true
            }
            // USER_FIRE_FORWARD: every active launcher fired along its
            // barrels (fired by the client).
            0xbb => {
                self.pending_fire_forward = true;
                true
            }
            // USER_FIRE_WEAPONS: the labels refreshed, the open target
            // view's names written again (`Slot15`); the event goes on to
            // the other handlers.
            0xcc => {
                self.label_refresh_timer = 1.0;
                if self.expanded && self.mode == 1 {
                    let view = self.player_target.clone().flatten();
                    self.slot15(ui, view.as_ref());
                }
                false
            }
            _ => false,
        }
    }

    /// The sub-target commands' and arrows' shared body: the next or
    /// previous one picked, the labels written, the name flashed.
    fn step_sub_target(&mut self, ui: &mut Ui, next: bool) {
        let view = self.player_target.clone().flatten();
        self.select_sub_target(view.as_ref(), next);
        self.slot15(ui, view.as_ref());
        other(ui, self.c.subtarget_name, 0x50, 1, 0x14);
    }

    /// `SelectNextSubTarget`, `SelectPreviousSubTarget`: a changed count
    /// starts the cursor again; the cursor steps and wraps, and the key
    /// there is picked for the view.
    fn select_sub_target(&mut self, view: Option<&TargetView>, next: bool) {
        let count = view.map_or(0, sub_target_total);
        if self.sub_target_count != count {
            self.sub_target_count = count;
            self.sub_target_cursor = 0;
        }
        let Some(view) = view.filter(|_| count > 0) else {
            return;
        };
        self.sub_target_cursor += if next { 1 } else { -1 };
        if self.sub_target_cursor >= count {
            self.sub_target_cursor = 0;
        } else if self.sub_target_cursor < 0 {
            self.sub_target_cursor = count - 1;
        }
        let key = usize::try_from(self.sub_target_cursor)
            .ok()
            .and_then(|i| view.sub_targets.get(i).copied());
        if let Some(key) = key.filter(|&k| k != SUBOBJ_ID_NONE) {
            self.pending_sub_target = Some((view.id, key));
        }
    }

    /// `GetMode`: raw, the mode; otherwise the mode while open and neither
    /// animation runs, else 3.
    #[must_use]
    pub fn get_mode(&self, raw: bool) -> i32 {
        if raw || (self.expanded && !self.mover.is_active() && !self.scaler.is_active()) {
            self.mode
        } else {
            3
        }
    }

    /// `SetMode`.
    pub fn set_mode(&mut self, mode: i32) {
        self.mode = mode;
    }

    /// `SetGameSessionFlags`: the bits of `mask` set or cleared in the
    /// panel's copy and, through the interface's services, in the client's
    /// word, which the client sends the server (`SetInterfaceState`).
    pub fn set_game_session_flags(&mut self, ui: &mut Ui, mask: u32, set: bool) {
        let _ = crate::session_flags::set_game_session_flags(&mut self.session_flags, mask, set);
        ui.services.set_game_session_flags(mask, set);
    }

    /// `PickSubTarget`: nothing until `SetupViewCamera` has enabled the
    /// pick, without a view object that is a `CEqObj` (class 0x103), or
    /// when the Win3D camera's ray at the cursor misses the panel
    /// (`HitTest`); else the view camera's ray at the cursor over the view
    /// object's parts ([`pick::pick_parts`]), a pick without a name (ids 0)
    /// when no part is hit.
    pub fn pick_sub_target(&self, ui: &mut Ui, id: NodeId) -> Option<tool_tip::SubTargetPick> {
        if !self.sub_target_pick_enabled {
            return None;
        }
        let view = self.view_object()?;
        if !view.caption.eq_obj {
            return None;
        }
        #[allow(clippy::cast_precision_loss)]
        let cursor = (ui.cursor.0 as f32, ui.cursor.1 as f32);
        let (from, to) = view_camera::view_ray(&self.view_camera, cursor);
        let direction = ui.camera.unproject(cursor.0, cursor.1);
        if !self.base_hit_test(ui, id, direction) {
            return None;
        }
        Some(pick::pick_parts(&view.geometry.parts, from, to))
    }

    /// The object the panel views (`ViewObject`): the player's ship's
    /// target the client handed, when it is the view.
    fn view_object(&self) -> Option<&TargetView> {
        self.player_target
            .as_ref()?
            .as_ref()
            .filter(|v| Some(v.id) == self.view_id)
    }

    /// `HUD_Target_Base::HitTest`: false without the drawn cursor, without
    /// the player's object or with the letterbox up; open, the box round
    /// `HitCenter` first, then `WinControl::HitTest`.
    fn base_hit_test(&self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        super::target_base_hit_gate(ui)
            && (super::target_base_hit_box(
                self.expanded,
                self.hit_center,
                self.hit_half_width,
                self.hit_half_height,
                ray,
            ) || base::hit_test(ui, id, &self.control, ray))
    }

    /// `HUD_Target::Slot14`, run by the draw right after the view panel's:
    /// with the view object, the player's ship, the target view drawn
    /// (option 0xb) and mode 1, the layer's viewport saved and
    /// `SetupViewCamera` run (the fixed orbit with option 0xc), which sets
    /// the layer's viewport and perspective to the view camera and enables
    /// the pick. A view with type bits 7 is drawn as a wire sphere (depth
    /// test off, the camera's vertical angle 45, the chrome colour at 80 %,
    /// the physical radius in the object's transform); the scan sweep
    /// follows. The interface camera and the saved viewport are put back,
    /// then the flashing sub-target of a `CEqObj` (its centre of mass, else
    /// the object's position) gets its bracket where it projects through
    /// the view camera. A view that is not a wire sphere draws its
    /// coloured part cache (`ColourViewParts`, `PartCacheDraw`), built from
    /// the wireframes the client read when the view changed.
    fn slot14(&mut self, ui: &mut Ui, host: &mut dyn DrawHost) {
        if self.view_object().is_none()
            || ui.services.game_option(OPT_SHIP_WIRES) == 0
            || self.mode != 1
        {
            return;
        }
        let fixed_orbit = ui.services.game_option(OPT_TARGET_WINDOW_LOCK) != 0;
        let hit = view_camera::HitBox {
            center: self.hit_center,
            half_width: self.hit_half_width,
            half_height: self.hit_half_height,
        };
        let (center, radius) = (self.view_center, self.view_radius);
        let mut camera = self.view_camera;
        let Some(view) = self.view_object().cloned() else {
            return;
        };
        let mut imm = host.immediate();
        let saved = imm.as_deref_mut().and_then(Immediate::viewport);
        let set = view_camera::setup_view_camera(
            &mut camera,
            &ui.camera,
            hit,
            fixed_orbit,
            &view.geometry,
            (center, radius),
            view.loot,
        );
        if set.is_some() {
            self.sub_target_pick_enabled = true;
            if let Some(imm) = imm.as_deref_mut() {
                imm.set_viewport(Some(camera.viewport));
                apply_camera_perspective(imm, &camera);
            }
        }
        let wire = view.caption.type_bits & 7 != 0;
        if wire && let Some(imm) = imm.as_deref_mut() {
            imm.disable(capability::DEPTH_TEST);
            camera.set_fov_y(view_camera::WIRE_FOV_Y);
            apply_camera_perspective(imm, &camera);
            imm.color4ubv(view_draw::wire_colour(crate::hud::receiver::HUD_CHROME));
            let eye = camera.view_transform();
            view_draw::draw_wire_sphere(
                imm,
                &eye,
                &view.geometry.transform,
                view.geometry.physical_radius,
            );
        } else if wire {
            camera.set_fov_y(view_camera::WIRE_FOV_Y);
        } else {
            let geometry = &view.geometry;
            match &geometry.wires {
                Some(wires) if !self.part_cache.built_from(wires) => {
                    part_cache::build_view_cache(
                        &mut self.part_cache,
                        wires,
                        crate::hud::receiver::HUD_CHROME,
                        &geometry.groups,
                        &geometry.equipment,
                    );
                }
                Some(_) => {}
                None => self.part_cache.clear(),
            }
            let blocked = crate::hud::contact_list::mouse_pick_blocked(ui);
            part_cache::colour_view_parts(
                &mut self.part_cache,
                crate::hud::receiver::HUD_CHROME,
                &geometry.groups,
                &geometry.equipment,
                self.sub_target_id,
                blocked,
                &ui.pulse,
            );
            if let Some(imm) = imm.as_deref_mut() {
                let (vertices, indices) = self.part_cache.lines();
                let eye = camera.view_transform();
                imm.draw_part_lines(&eye, &geometry.transform, &vertices, &indices);
            }
        }
        self.view_camera = camera;
        let Some(imm) = imm else {
            return;
        };
        #[allow(clippy::cast_possible_truncation)]
        let dt = ui.frame_time as f32;
        self.sweep.draw(
            imm,
            &self.view_camera,
            &view.geometry.hardpoints,
            self.scanner_open,
            dt,
        );
        imm.apply_interface_camera();
        if let Some(saved) = saved {
            imm.set_viewport_rect(saved);
        }
        if self.flash_sub_id == SUBOBJ_ID_NONE || !view.caption.eq_obj {
            return;
        }
        let at = view
            .geometry
            .sub_target_center
            .unwrap_or(view.geometry.transform.translation);
        let Some((x, y, _)) = self.view_camera.project(at) else {
            return;
        };
        view_draw::draw_flash(imm, ui.camera.viewport, (x, y), self.flash_timer);
    }

    /// `ButtonMover::IsActive() || ButtonScaler::IsActive()`.
    fn animating(&self) -> bool {
        self.mover.is_active() || self.scaler.is_active()
    }

    /// The mode switches' checked states (`SetProperty(0xc, ...)`).
    fn check_mode_buttons(&self, ui: &mut Ui, formation: bool) {
        other(
            ui,
            self.c.contact_list_button,
            0xc,
            usize::from(self.mode == 0),
            0,
        );
        other(
            ui,
            self.c.target_button,
            0xc,
            usize::from(self.mode == 1),
            0,
        );
        if formation {
            other(
                ui,
                self.c.formation_button,
                0xc,
                usize::from(self.mode == 2),
                0,
            );
        }
    }

    /// The panel's hit box (`HalfExtents`, `HitOffset`).
    fn set_hit_box(&mut self, half: [f32; 2], offset: [f32; 2]) {
        self.control.half_extents = Vector::new(half[0], half[1], 0.0);
        self.control.hit_offset = Vector::new(offset[0], offset[1], 0.0);
    }

    /// `Slot12`: the open (the toggle slides to the panel's corner, the
    /// bottom row drops) or the close (the panel controls hidden, the view
    /// panel shrinks).
    pub fn slot12(&mut self, ui: &mut Ui) {
        if self.animating() {
            return;
        }
        if !self.expanded {
            self.mover.start(ANIM_SECONDS);
            self.mover
                .add_button(self.c.toggle_button, self.home_position, v(TOGGLE_OPEN));
            let row = self.bottom_row([0, 1, 2, 3, 4]);
            for (i, control) in row.into_iter().enumerate() {
                let from = Vector::new(ROW_X[i], ROW_Y, ROW_Z[i]);
                let to = Vector::new(ROW_X[i], ROW_LOWERED_Y, ROW_Z[i]);
                self.mover.add_button(control, from, to);
            }
            self.label_refresh_timer = 1.0;
            other(ui, self.c.ship_name, 0x50, 1, 0x14);
            other(ui, self.c.subtarget_name, 0x50, 1, 0x14);
            return;
        }
        self.slot13(ui, true);
        self.scaler.start(ANIM_SECONDS);
        self.scaler.add_button(self.c.view_panel, 1.0, SCALE_SMALL);
        clear(ui, self.c.formation_button);
    }

    /// The bottom row in the mover's order: the next enemy, scan, tractor,
    /// then the comm and request group buttons in the order `order`'s 3
    /// and 4 pick (`Slot12` has comm first, `OnScaleFinished` request
    /// group first), the two switches and the minimized frame.
    fn bottom_row(&self, order: [usize; 5]) -> [Option<NodeId>; 8] {
        let first = [
            self.c.next_enemy_button,
            self.c.scan_button,
            self.c.tractor_button,
            self.c.comm_button,
            self.c.request_group_button,
        ];
        [
            first[order[0]],
            first[order[1]],
            first[order[2]],
            first[order[3]],
            first[order[4]],
            self.c.contact_list_button,
            self.c.target_button,
            self.c.minimized_frame,
        ]
    }

    /// `Slot13`: the open panel's controls hidden or shown.
    pub fn slot13(&self, ui: &mut Ui, hidden: bool) {
        for control in [
            self.c.view_panel,
            self.c.ship_name,
            self.c.subtarget_name,
            self.c.close_button,
            self.c.rank_text,
            self.c.previous_button,
            self.c.next_button,
            self.c.trade_button,
        ] {
            hide(ui, control, hidden);
        }
    }

    /// `OnMoveFinished` (`HudTarget`'s, which replaces the base's): the
    /// open's slide ended (the panel controls shown, the toggle and the
    /// minimized frame hidden, the view panel grows), or the close's (the
    /// panel is collapsed).
    fn on_move_finished(&mut self, ui: &mut Ui, id: NodeId) {
        if !self.expanded {
            self.slot13(ui, false);
            clear(ui, self.c.toggle_button);
            clear(ui, self.c.minimized_frame);
            self.scaler.start(ANIM_SECONDS);
            self.scaler.add_button(self.c.view_panel, SCALE_SMALL, 1.0);
            if self.scaler.update(ui, ui.frame_time) {
                self.on_scale_finished(ui, id);
            }
            return;
        }
        self.expanded = false;
        self.set_game_session_flags(ui, 1, false);
        self.check_mode_buttons(ui, true);
        self.set_hit_box([0.109, 0.02], [-0.402, -0.371]);
        self.label_refresh_timer = 1.0;
    }

    /// `OnScaleFinished`: the view panel at full size (the panel is open,
    /// its buttons moved to the top row) or gone (the toggle slides home
    /// and the bottom row rises).
    fn on_scale_finished(&mut self, ui: &mut Ui, id: NodeId) {
        let c = self.c;
        if !self.expanded {
            self.expanded = true;
            self.set_game_session_flags(ui, 1, true);
            set_pos(ui, c.next_enemy_button, -0.465, TOP_Y, 0.0);
            set_pos(ui, c.scan_button, -0.397, TOP_Y, 0.0);
            set_pos(ui, c.tractor_button, -0.397, TOP_Y, 0.0);
            set_pos(ui, c.comm_button, -0.431, TOP_Y, 0.0);
            set_pos(ui, c.request_group_button, -0.431, TOP_Y, 0.0);
            set_pos(ui, c.contact_list_button, -0.295, TOP_Y, 0.0);
            set_pos(ui, c.target_button, -0.329, TOP_Y, 0.0);
            set_pos(ui, c.formation_button, -0.363, TOP_Y, 0.0);
            if self.mode == 1 {
                // `Slot15`, the view object's labels, has nothing to show
                // without one (D1125).
                clear(ui, c.toggle_button);
                clear(ui, c.minimized_frame);
                show(ui, c.rank_text);
                show(ui, c.previous_button);
                show(ui, c.next_button);
                show(ui, c.trade_button);
            } else {
                base::set_hidden_with_children(ui, id, true);
                show(ui, Some(id));
                show(ui, c.view_panel);
                show(ui, c.close_button);
                for control in [
                    c.ship_name,
                    c.subtarget_name,
                    c.rank_text,
                    c.previous_button,
                    c.next_button,
                    c.trade_button,
                ] {
                    clear(ui, control);
                }
            }
            self.label_refresh_timer = 1.0;
            show(ui, c.contact_list_button);
            show(ui, c.target_button);
            show(ui, c.next_enemy_button);
            // The reference sets the target switch's bits twice.
            show(ui, c.target_button);
            hide(ui, c.formation_button, !self.formation_available);
            self.check_mode_buttons(ui, true);
            self.set_hit_box([0.131, 0.117], [-0.379, -0.266]);
            return;
        }

        self.mover.start(ANIM_SECONDS);
        self.mover
            .add_button(c.toggle_button, v(TOGGLE_OPEN), self.home_position);
        let lowered = ROW_LOWERED_Y;
        set_pos(ui, c.next_enemy_button, -0.479, lowered, 0.0);
        set_pos(ui, c.scan_button, -0.411, lowered, 0.0);
        set_pos(ui, c.tractor_button, -0.411, lowered, 0.0);
        set_pos(ui, c.comm_button, -0.445, lowered, 0.0);
        set_pos(ui, c.request_group_button, -0.445, lowered, 0.0);
        set_pos(ui, c.contact_list_button, -0.343, lowered, 0.0);
        set_pos(ui, c.target_button, -0.377, lowered, 0.0);
        hide(ui, c.minimized_frame, false);
        set_pos(ui, c.minimized_frame, -0.4105, lowered, -1.0);
        let row = self.bottom_row([0, 1, 2, 4, 3]);
        for (i, control) in row.into_iter().enumerate() {
            let from = Vector::new(ROW_X[i], ROW_LOWERED_Y, ROW_Z[i]);
            let to = Vector::new(ROW_X[i], ROW_Y, ROW_Z[i]);
            self.mover.add_button(control, from, to);
        }
    }

    /// `ButtonMover::Update` with the owner's `OnMoveFinished`.
    fn update_mover(&mut self, ui: &mut Ui, id: NodeId) {
        if self.mover.update(ui, ui.frame_time) {
            self.on_move_finished(ui, id);
        }
    }

    /// `ButtonScaler::Update` with the owner's `OnScaleFinished`.
    fn update_scaler(&mut self, ui: &mut Ui, id: NodeId) {
        if self.scaler.update(ui, ui.frame_time) {
            self.on_scale_finished(ui, id);
        }
    }

    /// `FHudSubTargetFlash::Update`: a new sub-target restarts the flash
    /// (UI sound 0x18 for one), and a running flash runs down to 0.
    fn update_flash(&mut self, ui: &mut Ui, sub: u16) {
        if sub != self.flash_sub_id {
            self.flash_sub_id = sub;
            self.flash_timer = FLASH_SECONDS;
            if sub != SUBOBJ_ID_NONE {
                ui.services.play_or_rewind_ui_sound_slot(0x18);
            }
        }
        if self.flash_timer > 0.0 {
            #[allow(clippy::cast_possible_truncation)]
            let dt = ui.frame_time as f32;
            self.flash_timer = r(f64::from(self.flash_timer) - f64::from(dt));
            if self.flash_timer < 0.0 {
                self.flash_timer = 0.0;
            }
        }
    }

    /// `HUD_Target_Base::Update`: the children, the slide, then (open) the
    /// sub-target tool tip over the part under the mouse
    /// (`UpdateSubTargetToolTip` with `PickSubTarget`).
    fn base_update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        self.update_mover(ui, id);
        if self.expanded {
            let blocked = super::contact_list::mouse_pick_blocked(ui);
            let pick = if blocked {
                None
            } else {
                self.pick_sub_target(ui, id)
            };
            self.sub_target_id = tool_tip::update_sub_target_tool_tip(ui, blocked, pick);
        }
    }

    /// `UpdateButtons`: once a second of frame time, the view's labels
    /// (`Slot15`), the sub-target arrows, the rank line, and the scan,
    /// tractor, comm and request group buttons for the view object, then
    /// the trade button; before the labels their reputation colour.
    fn update_buttons(&mut self, ui: &mut Ui, full: bool, view: Option<&TargetView>) {
        self.label_refresh_timer = r(ui.frame_time + f64::from(self.label_refresh_timer));
        // FCOM 1.0 / TEST AH,0x41: on only when strictly above 1.
        if self.label_refresh_timer.partial_cmp(&1.0) != Some(std::cmp::Ordering::Greater) {
            return;
        }
        self.label_refresh_timer = r(f64::from(self.label_refresh_timer) - 1.0);
        let c = self.c;
        if self.expanded && view.is_some() && full {
            self.label_colours(ui, view);
            self.slot15(ui, view);
        }
        let ship_view = view.filter(|v| v.ship);
        let mut sub_targets = view.is_some() && self.sub_target_count > 0;
        if ship_view.is_some_and(|v| v.caption.type_bits & 0x20_0000 == 0) {
            sub_targets = false;
        }
        let arrows_hidden = !(sub_targets && self.expanded);
        if full {
            hide(ui, c.previous_button, arrows_hidden);
            hide(ui, c.next_button, arrows_hidden);
            // The rank line: a ship view, open and not sliding.
            match ship_view {
                Some(v) => {
                    if self.expanded && !self.mover.is_active() {
                        show(ui, c.rank_text);
                        let mut rank = v.toughness;
                        if rank < 0.0 || rank > RANK_MAX {
                            rank = self.shown_rank;
                        }
                        if rank != self.shown_rank {
                            self.shown_rank = rank;
                            let mut line = ui.ids_string(0x619);
                            line.extend(
                                format!(" {}", neuron_core::num::trunc_to_i32(f64::from(rank)))
                                    .encode_utf16(),
                            );
                            if let Some(t) = c.rank_text {
                                ui.property(t, Property::SetText(Some(&line)));
                            }
                        }
                    }
                }
                None => clear(ui, c.rank_text),
            }
        }
        let loot = view.is_some_and(|v| v.loot);
        if c.scan_button.is_some() {
            let shown = !loot
                && ship_view.is_some_and(|v| v.cargo_scan_range.is_some_and(|r| v.distance <= r));
            hide(ui, c.scan_button, !shown);
            let scanner = ui.find_by_name(b"NN_Scanner");
            self.scanner_open = scanner.is_some();
            other(ui, c.scan_button, 0xc, usize::from(self.scanner_open), 0);
            if let Some(scanner) = scanner
                && !shown
            {
                ui.send_broadcast(scanner, 0xef02, 0, 0);
            }
        }
        hide(ui, c.tractor_button, !loot);
        if c.comm_button.is_some() {
            let (player_ship, comm_hidden) = match ship_view {
                Some(v) => (v.player_ship, v.player_ship),
                None => (false, true),
            };
            hide(ui, c.comm_button, comm_hidden);
            hide(ui, c.request_group_button, !player_ship);
        }
        self.update_trade_button(ui);
    }

    /// `Slot15`: the view's names in the two labels, shown only while open
    /// and still: an unvisited solar its type; otherwise the caption's
    /// name line and, without a flashing sub-target's name, its location
    /// line, in "PlayerName" for a player's ship, else "HudSmall".
    fn slot15(&mut self, ui: &mut Ui, view: Option<&TargetView>) {
        let c = self.c;
        let (Some(name), Some(sub)) = (c.ship_name, c.subtarget_name) else {
            return;
        };
        hide(ui, Some(name), true);
        hide(ui, Some(sub), true);
        ui.property(name, Property::Other(0x1e, 1, 0));
        ui.property(sub, Property::Other(0x1e, 1, 0));
        let Some(view) = view.filter(|v| v.caption.type_bits != u32::MAX) else {
            return;
        };
        let shown = self.expanded && !self.mover.is_active() && !self.scaler.is_active();
        let hidden = !shown;
        let ids = |id: u32| ui_ids(ui, id);
        if view.unvisited {
            let text = ids(super::caption::object_type_ids(view.caption.type_bits));
            ui.property(name, Property::SetText(Some(&text)));
            hide(ui, Some(name), hidden);
            hide(ui, Some(sub), true);
            return;
        }
        let font: &[u8] = if view.player_ship {
            b"PlayerName"
        } else {
            b"HudSmall"
        };
        for label in [name, sub] {
            set_label_font(ui, label, font);
            let mut offset = ui
                .win_control(label)
                .map_or(Vector::ZERO, |w| w.home_offset);
            if view.player_ship {
                offset.y = r(f64::from(offset.y) - 0.004);
            }
            ui.property(label, Property::Offset(offset));
        }
        let first = super::caption::build(
            &view.caption,
            0,
            true,
            view.system,
            &mut super::caption::UiText(ui),
        );
        if let Some(text) = first {
            ui.property(name, Property::SetText(Some(&text)));
            hide(ui, Some(name), hidden);
            // The flashing sub-target's name (`GetSubTargetName`), else the
            // location line; the label keeps its text when that fails.
            let name = if self.flash_sub_id == SUBOBJ_ID_NONE || view.sub_target_name == 0 {
                Vec::new()
            } else {
                ui_ids(ui, view.sub_target_name)
            };
            if name.is_empty() {
                if let Some(line) = super::caption::build(
                    &view.caption,
                    1,
                    true,
                    view.system,
                    &mut super::caption::UiText(ui),
                ) {
                    ui.property(sub, Property::SetText(Some(&line)));
                }
            } else {
                ui.property(sub, Property::SetText(Some(&name)));
            }
            hide(ui, Some(sub), hidden);
            return;
        }
        // No caption: the names built by hand.
        let (name_text, sub_text) = self.hand_built_names(ui, view);
        ui.property(name, Property::SetText(Some(&name_text)));
        hide(ui, Some(name), hidden);
        ui.property(sub, Property::SetText(Some(&sub_text)));
        hide(ui, Some(sub), hidden);
    }

    /// `Slot15`'s names without a caption: the pilot's name
    /// (`GetShipPilotName`, the vibe's display name) or else the object's
    /// `ids_name`; under it the flashing sub-target's name, or for a ship
    /// without one its group's name (`CShip::get_group_name`). (Its own
    /// unvisited-solar branch is not reached: `Slot15` answered those
    /// first.)
    fn hand_built_names(&self, ui: &Ui, view: &TargetView) -> (Vec<u16>, Vec<u16>) {
        let mut text = super::caption::UiText(ui);
        let pilot = if view.ship {
            view.caption
                .names
                .as_ref()
                .map(|n| n.display_name.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let have_pilot = !pilot.is_empty();
        let mut sub_text = Vec::new();
        if self.flash_sub_id != SUBOBJ_ID_NONE {
            if view.sub_target_name != 0 {
                sub_text = ui_ids(ui, view.sub_target_name);
            }
        } else if view.ship && view.group_name != 0 {
            sub_text = super::caption::ids_into(&mut text, view.group_name, 0x80);
        }
        let name_text = if have_pilot {
            pilot
        } else {
            super::caption::ids_into(&mut text, view.caption.ids_name, 0x80)
        };
        (name_text, sub_text)
    }

    /// Both labels coloured by the view's reputation colour
    /// (`HudReputationColor(Target, ViewObject)`, `SetProperty(0x33)`).
    fn label_colours(&self, ui: &mut Ui, view: Option<&TargetView>) {
        let c = self.c;
        if let (Some(view), Some(name), Some(sub)) = (view, c.ship_name, c.subtarget_name) {
            let rgba = view.reputation.to_le_bytes();
            ui.property(name, Property::Colour(rgba, true));
            ui.property(sub, Property::Colour(rgba, true));
        }
    }

    /// `Slot16`: the view changed: the flashing sub-target dropped, the
    /// scanner window told, the open information window shown the view
    /// object (`ShowObjectInfo`), the labels coloured, the sub-targets
    /// counted again.
    fn slot16(&mut self, ui: &mut Ui, view: Option<&TargetView>) {
        self.flash_sub_id = SUBOBJ_ID_NONE;
        self.sweep.cursor = 0;
        let scanner = ui.find_by_name(b"NN_Scanner");
        if let Some(scanner) = scanner {
            ui.send_broadcast(scanner, 0xef02, 0, 0);
        }
        if let Some(view) = view.filter(|v| !v.lost)
            && let Some(help) = ui.find_by_name(crate::neuronet::help::CLASS)
        {
            crate::neuronet::help::show_object(ui, help, view.info.clone());
        }
        self.label_colours(ui, view);
        let c = self.c;
        other(ui, c.ship_name, 0x50, 1, 0x14);
        other(ui, c.subtarget_name, 0x50, 1, 0x14);
        self.sub_target_count = view.map_or(0, sub_target_total);
        if let Some(view) = view.filter(|v| !v.lost) {
            self.clear_player_target = view.hostile;
            // `OpenScanner`: the scanner was open, so the new target is
            // scanned at once (applied by the client).
            self.pending_scan |= scanner.is_some();
        }
        self.withdraw_trade = true;
    }

    /// `UpdateTradeButton`: the button shown for another player's ship
    /// within 1500 of the player while no trade window is open. Out of
    /// range, or without a ship view, a requested or open trade is given up
    /// (`WithdrawTrade`).
    fn update_trade_button(&mut self, ui: &mut Ui) {
        let view = self.player_target.as_ref().and_then(Option::as_ref);
        let ship = view.filter(|v| v.ship);
        let distance = ship.map_or(SCAN_DEFAULT_DISTANCE, |v| v.distance);
        if ship.is_none() || distance > TRADE_RANGE {
            self.withdraw_trade = true;
        }
        let trade_open = crate::neuronet::trade::find(ui).is_some();
        let enable = !trade_open
            && distance <= TRADE_RANGE
            && ship.is_some_and(|v| {
                v.caption.owner_player != 0 && v.caption.owner_player != self.connection_id
            });
        hide(ui, self.c.trade_button, !enable);
    }
}

/// The player's target as the target panel last had it
/// (`SyncPlayerTarget`): `None` without the panel or before the client's
/// first, `Some(None)` without a target.
#[must_use]
pub fn player_target(ui: &Ui) -> Option<Option<&TargetView>> {
    let panel = ui.registered().find_map(|id| ui.widget::<HudTarget>(id))?;
    panel.player_target.as_ref().map(Option::as_ref)
}

/// `kRankMax`.
const RANK_MAX: f32 = 10_000.0;

/// `GetIdsStringWWithRawFallback`.
fn ui_ids(ui: &Ui, ids: u32) -> Vec<u16> {
    ui.ids_string(ids)
}

/// `TextControl::SetFont` by the font's name.
fn set_label_font(ui: &mut Ui, label: NodeId, name: &[u8]) {
    ui.with_widget(label, (), |w, ui| {
        if let Some(t) = w.as_any_mut().downcast_mut::<TextControlWidget>() {
            t.text.set_font_by_name(ui, name);
        }
    });
}

/// A double expression stored to a `float` (T11).
#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

impl Widget for HudTarget {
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
    /// `HUD_Target_Base::HitTest`: false without the drawn cursor, without
    /// the player's object or with the letterbox up; open, the box round
    /// `HitCenter` first, then `WinControl::HitTest`.
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        self.base_hit_test(ui, id, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `HudTarget::Create`: the children with the collapsed hit box, the
    /// toggle's spin and the labels' home offsets, the open panel's
    /// controls hidden with the arrows and the trade button, the mode
    /// switches checked, the offset (0, 0, -1), the position again, then
    /// `Win3D::Create`. The tool tip's style list (a `StyleNode` and ids
    /// 0x60070) comes with the draw.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let home = self.home_position;
        let mut made = Controls::default();
        ui.lend(id, self, |ui| made = Controls::create(ui, id, home));
        self.c = made;
        self.set_hit_box([0.109, 0.02], [-0.402, -0.371]);
        self.slot13(ui, true);
        hide(ui, self.c.previous_button, true);
        hide(ui, self.c.next_button, true);
        hide(ui, self.c.trade_button, true);
        self.check_mode_buttons(ui, false);
        base::set_offset(ui, id, self, Vector::new(0.0, 0.0, -1.0));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        base::set_position(ui, id, &mut self.control, position);
        ui.base_create(id, parent)
    }
    /// `HudTarget::Update`.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if self.first_update {
            self.first_update = false;
            let session_expanded = self.session_flags & 1 != 0;
            if session_expanded != self.expanded {
                self.slot12(ui);
            }
        }
        // `SyncPlayerTarget` (its clear of a target without a client
        // object), then the clear of a target that is a ship cloaked to at
        // least 1 or more than 10 km away (`ClearTargetOf`): the panel sees
        // the target gone at once, the client clears it after the
        // interface's update, before the server's tick.
        if let Some(Some(view)) = self.player_target.as_ref()
            && (view.lost || view.cloaked || view.far)
        {
            self.pending_lost_clear = Some(view.id);
            self.player_target = Some(None);
        }
        let c = self.c;
        if self.animating() {
            hide(
                ui,
                c.toggle_button,
                self.expanded && !self.mover.is_active(),
            );
            self.update_scaler(ui, id);
            self.update_trade_button(ui);
            self.base_update(ui, id);
            return;
        }
        if self.expanded {
            // The formation button: the player's ship in formation or with
            // followers (single player's test; multiplayer's group, P6.1).
            let formation = self.player_formation;
            hide(ui, c.formation_button, !formation);
            if !formation && self.mode == 2 {
                self.mode = 0;
            }
            self.formation_available = formation;
        }
        // The player ship's target becomes the view object
        // (`SyncPlayerTarget`, `SetViewObject`): a lost target drops the
        // open panel back to the contact list.
        let view = self.player_target.clone().flatten();
        if let Some(target) = self.player_target.clone() {
            if target.is_none() && self.had_view_object && self.expanded {
                self.mode = 0;
            }
            // `SetViewObject`: a changed view runs `Slot16`.
            let id = target.as_ref().map(|t| t.id);
            if id != self.view_id {
                self.view_id = id;
                self.slot16(ui, target.as_ref());
                // The view's instance bounds: its centre and radius.
                if let Some((center, radius)) = target.as_ref().and_then(|t| t.geometry.bounds) {
                    self.view_center = center;
                    self.view_radius = radius;
                }
            }
            self.had_view_object = target.is_some();
        }
        if self.mode != self.shown_mode {
            self.check_mode_buttons(ui, true);
        }
        // The target was lost while hostile: the closest enemy next. The
        // posted command's handler wants the mouse pick free.
        if self.view_id.is_none() && self.clear_player_target {
            self.clear_player_target = false;
            self.pending_replacement = !super::contact_list::mouse_pick_blocked(ui);
        }
        if self.expanded && self.mode != 1 {
            if self.shown_mode == 1 {
                base::set_hidden_with_children(ui, id, true);
                show(ui, Some(id));
                for control in [
                    c.view_panel,
                    c.close_button,
                    c.contact_list_button,
                    c.next_enemy_button,
                    c.target_button,
                ] {
                    show(ui, control);
                }
                hide(ui, c.formation_button, !self.formation_available);
                self.label_refresh_timer = 1.0;
            }
            self.shown_mode = self.mode;
            ui.base_update(id);
            self.update_mover(ui, id);
            self.update_scaler(ui, id);
            self.update_buttons(ui, false, view.as_ref());
            return;
        }
        if self.expanded && self.shown_mode != 1 {
            self.shown_mode = self.mode;
            for control in [
                c.ship_name,
                c.subtarget_name,
                c.rank_text,
                c.previous_button,
                c.next_button,
                c.trade_button,
            ] {
                show(ui, control);
            }
            clear(ui, c.toggle_button);
        }
        self.base_update(ui, id);
        if self.player_target.is_some()
            && let Some(view) = view.as_ref()
        {
            // The flashing sub-target follows the player's.
            let changed = view.sub_target != self.flash_sub_id;
            self.update_flash(ui, view.sub_target);
            if self.expanded && changed {
                self.slot15(ui, Some(view));
                other(ui, c.subtarget_name, 0x50, 1, 0x14);
            }
            self.update_buttons(ui, true, Some(view));
            return;
        }
        hide(ui, c.ship_name, true);
        hide(ui, c.subtarget_name, true);
        hide(ui, c.rank_text, true);
        clear(ui, c.previous_button);
        clear(ui, c.next_button);
        clear(ui, c.trade_button);
        self.update_buttons(ui, true, None);
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `HudTarget::Draw` (the space state's initialisation gate aside,
    /// D1286): nothing behind the letterbox; while either animation runs
    /// the trade button draws when shown, and while the scaler runs only
    /// the view panel draws; otherwise `HUD_Target_Base::Draw` draws the
    /// shown children, with the cursor drawn, a player ship and no
    /// letterbox, and open and not sliding, the target view's camera
    /// (`Slot14`) after the view panel's draw.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if ui.services.letterbox_visible() {
            return;
        }
        let animating = self.mover.is_active() || self.scaler.is_active();
        if animating
            && let Some(trade) = self.c.trade_button
            && ui.node(trade).is_some_and(|n| n.flags & VISIBLE != 0)
        {
            ui.draw_node(trade, host);
        }
        if self.scaler.is_active() {
            if let Some(panel) = self.c.view_panel {
                ui.draw_node(panel, host);
            }
            return;
        }
        if !crate::hud::target_base_hit_gate(ui) {
            return;
        }
        ui.draw_children(id, host);
        let panel_visible = self
            .c
            .view_panel
            .and_then(|v| ui.node(v))
            .is_some_and(|n| n.flags & VISIBLE != 0);
        if self.expanded && !self.mover.is_active() && panel_visible {
            self.slot14(ui, host);
        }
    }
    /// `HudTarget::MouseEvent`: a left button event (`Field0 == -1`) hides
    /// the tool tip; with a picked sub-target, its press (`Field1 == 2`)
    /// plays UI sound 0x18 and picks that sub-target of the view for the
    /// client to send (the camera's command 0x1c). Every event is taken.
    fn mouse_event(&mut self, ui: &mut Ui, _id: NodeId, event: MouseButton) -> bool {
        if event.field0() == -1 {
            ui.hide_tooltip();
            if self.sub_target_id != SUBOBJ_ID_NONE
                && event.field1() == 2
                && let Some(view) = self.view_id
            {
                ui.services.play_or_rewind_ui_sound_slot(0x18);
                self.pending_sub_target = Some((view, self.sub_target_id));
            }
        }
        true
    }
    /// `HudTarget::SetProperty` over `HUD_Target_Base::SetProperty`: the
    /// close button's and the toggle's clicks run `Slot12`; with a view
    /// object the sub-target arrows step its sub-targets and the comm
    /// button hails it, both served by the client as the click returns.
    /// The group invite's and the trade's buttons, which show for another
    /// player's ship, post their keys' commands (0xc9, 0xca). Nothing reaches
    /// `WinControl`'s handler.
    fn property(&mut self, ui: &mut Ui, _id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        {
            if Some(from) == self.c.close_button {
                self.slot12(ui);
                return 1;
            }
            if Some(from) == self.c.toggle_button {
                self.slot12(ui);
            }
            if let Some(view) = self.player_target.as_ref().and_then(Option::as_ref) {
                let next = Some(from) == self.c.next_button;
                if next || Some(from) == self.c.previous_button {
                    self.step_sub_target(ui, next);
                } else if Some(from) == self.c.request_group_button {
                    if view.ship && view.caption.owner_player != 0 {
                        ui.post_command(0xc9);
                    }
                    return 1;
                } else if Some(from) == self.c.comm_button {
                    self.pending_hail = Some(view.id);
                } else if Some(from) == self.c.trade_button {
                    ui.post_command(0xca);
                    return 1;
                } else {
                    return 0;
                }
                ui.request(crate::client::ClientRequest::HudPanelCommands);
                return 1;
            }
        }
        0
    }
}

/// The element (`HUD_Target`'s `HUDItem` face).
#[derive(Debug)]
pub struct HudTargetItem {
    pub window: NodeId,
}

impl HudItem for HudTargetItem {
    fn name(&self) -> &[u8] {
        SECTION
    }
    fn type_name(&self) -> &'static str {
        "class HudTarget"
    }
    fn window(&self) -> Option<NodeId> {
        Some(self.window)
    }
}

/// `HUDFACTORY<HudTarget>::Create`: the constructor, which sets the
/// toggle's home spot, makes the window (`Create(0, 0)`), names it
/// "HUD_Target", sets the open panel's hit box, registers the events and
/// asks for the first update's check of the session flags.
pub fn create(_reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let id = ui.alloc(Some(Box::new(HudTarget {
        home_position: v(HOME),
        sub_target_id: SUBOBJ_ID_NONE,
        flash_sub_id: SUBOBJ_ID_NONE,
        session_flags: 3,
        ..HudTarget::default()
    })));
    ui.with_widget(id, false, |w, ui| {
        w.create(ui, id, None, &mut Payload::None)
    });
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(NAME));
        n.class_name = Some("HUD_Target");
        // A wide surface's left edge (`CornerShare`, `hud_widescreen.cpp`).
        n.anchor = Anchor::Edge(-1.0);
    }
    if let Some(t) = ui.widget_mut::<HudTarget>(id) {
        t.hit_center = Vector::new(-0.387, -0.29, -1.0);
        t.hit_half_width = 0.11;
        t.hit_half_height = 0.11;
        t.shown_rank = -1.0;
        t.first_update = true;
    }
    for event in EVENTS {
        ui.services.register_event(id, event);
    }
    Some(Box::new(HudTargetItem { window: id }))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod view_tests;
