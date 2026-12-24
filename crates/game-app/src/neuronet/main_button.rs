//! The NeuroNet bar (`nn_main_button.cpp`, the factory class
//! "NN_MainButton"): the row of NeuroNet icons at the top right of the
//! screen (nav map, inventory, mission log, player info, help and, in
//! multiplayer, chat and group) that slide out and open their panel.
//!
//! The port: the construction (`NN_MainButton::NN_MainButton` and
//! `Create`), `NnSystemInit`'s window ([`system_init`]), and the panels'
//! open and close: `OnEvent`'s commands ([`on_event`]), `OpenPanel`,
//! `ClosePanel`, the slide and scale (`ButtonMover`, `ButtonScaler`) with
//! `OnMoveFinished` and `OnScaleFinished`, `MakeScaledBackground`,
//! `UpdateRootHighlights`, `Update`'s animations and dealer re-opens,
//! `Draw`'s conditions and `SetProperty`'s 0x4f while animating. The panel
//! windows are made by the owner's [`PanelMaker`] (the reference's
//! `WinFactoryCreate` reads the client's globals in each window's
//! `Create`), `OnEvent` 0x6e's objective requeue and the icons' and the
//! dealer's posted commands (`HudPostCommand`, the client's dispatch as
//! the call returns, decision O70).

use neuron_client::ui::children::{
    ButtonInit, StaticInit, create_button_control, create_static_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::button::ButtonWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_client::ui::widescreen::Anchor;
use neuron_core::math::{Matrix, Transform, Vector};

use crate::hud::button_mover::{ButtonMover, ButtonScaler};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_MainButton";
/// The class name as the factory registers it.
const CLASS_NAME: &str = "NN_MainButton";

/// The HUD events `Create` registers on the `Event::Handler` face, in its
/// order: the panel ids, then 0x6e and 0x6b.
pub const EVENTS: [u32; 9] = [0x63, 0x66, 0x67, 0x65, 0x6a, 0x68, 0x69, 0x6e, 0x6b];

/// The panel slots (`Buttons`, `Roots` and the per-panel tables).
pub const SLOTS: usize = 7;

/// The sound of every icon button.
const SELECT_SOUND: &[u8] = b"ui_select_item";

/// The bits of a reference `float`.
const fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}

const fn v(x: u32, y: u32, z: u32) -> Vector {
    Vector::new(f(x), f(y), f(z))
}

/// An icon pair: the button's name, the root's name, the mesh, x, the
/// root's tool tip and its command (the panel id).
type Pair = (&'static [u8], &'static [u8], &'static [u8], u32, i32, i32);

/// The five pairs of both modes, in `Create`'s order.
const COMMON_PAIRS: [Pair; 5] = [
    (
        b"NNNavmapButton",
        b"NNNavmapButtonRoot",
        b"interface\\NeuroNet\\icons\\NN_Map.3db",
        0x3ee9_78d6,
        0x3fc,
        0x63,
    ),
    (
        b"NNInventoryButton",
        b"NNInventoryButtonRoot",
        b"interface\\NeuroNet\\icons\\NN_Inventory.3db",
        0x3f01_0625,
        0x3ed,
        0x66,
    ),
    (
        b"NNMissionLogButton",
        b"NNMissionLogButtonRoot",
        b"interface\\NeuroNet\\icons\\NN_storystar.3db",
        0x3ed0_e561,
        0x421,
        0x67,
    ),
    (
        b"NNPlayerInfoButton",
        b"NNPlayerInfoButtonRoot",
        b"interface\\NeuroNet\\icons\\NN_PlayerStatus.3db",
        0x3f0d_4fe0,
        0x55f,
        0x65,
    ),
    (
        b"NNHelpButton",
        b"NNHelpButtonRoot",
        b"interface\\NeuroNet\\icons\\NN_info.3db",
        0x3f19_999a,
        0x570,
        0x6a,
    ),
];

/// The multiplayer pairs: chat and group.
const MULTIPLAYER_PAIRS: [Pair; 2] = [
    (
        b"NNChatButton",
        b"NNChatButtonRoot",
        b"interface\\NeuroNet\\icons\\NN_Chat.3db",
        0x3eb8_51ec,
        0x435,
        0x68,
    ),
    (
        b"NNGroupButton",
        b"NNGroupButtonRoot",
        b"interface\\NeuroNet\\icons\\NN_request.3db",
        0x3e9f_be78,
        0x560,
        0x69,
    ),
];

/// Where each button slides to when its panel opens (`OpenTarget`).
pub const OPEN_TARGET: [Vector; SLOTS] = [
    v(0, 0x3d75_c28f, 0xbfa0_0000),
    v(0, 0x3d8f_5c29, 0xbfa0_0000),
    v(0, 0x3d8f_5c29, 0xbfa0_0000),
    v(0, 0x3da3_d70a, 0xbfa0_0000),
    v(0, 0x3da3_d70a, 0xbfa0_0000),
    v(0, 0x3d61_47ae, 0xbf80_0000),
    v(0, 0x3d4c_cccd, 0xbf80_0000),
];

/// Where the open button sits while its panel shows (`PanelOrigin`, which
/// `SetPanelOrigin` overrides).
pub const PANEL_ORIGIN: [Vector; SLOTS] = [
    v(0xbf1e_b852, 0x3e99_999a, 0xbfa0_0000),
    v(0, 0x3d9b_a5e3, 0xbfa4_dd2f),
    v(0, 0x3d9b_a5e3, 0xbfa4_dd2f),
    v(0, 0x3d9b_a5e3, 0xbfa4_dd2f),
    v(0, 0x3d9b_a5e3, 0xbfa4_dd2f),
    v(0, 0, 0xbf80_0000),
    v(0, 0, 0xbf80_0000),
];

/// The "ScaledBackground" positions (`BackgroundPosition`).
pub const BACKGROUND_POSITION: [Vector; SLOTS] = [
    v(0, 0x3d8f_5c29, 0xbfbc_28f6),
    v(0, 0x3d9b_a5e3, 0xbfa4_dd2f),
    v(0, 0x3d9b_a5e3, 0xbfa4_dd2f),
    v(0, 0x3d9b_a5e3, 0xbfa4_dd2f),
    v(0, 0x3d9b_a5e3, 0xbfa4_dd2f),
    v(0, 0x3d61_47ae, 0xbf80_0000),
    v(0, 0x3d4c_cccd, 0xbf80_0000),
];

/// The background's collapsed scale per slot (`PanelScale`).
pub const PANEL_SCALE: [f32; SLOTS] = [
    f(0x3da3_d70a),
    f(0x3d4c_cccd),
    f(0x3d4c_cccd),
    f(0x3d4c_cccd),
    f(0x3d4c_cccd),
    f(0x3da3_d70a),
    f(0x3da3_d70a),
];

/// `0.3f`, the duration of every slide and scale.
pub const ANIM_SECONDS: f32 = f(0x3e99_999a);

/// The "ScaledBackground" mesh of each panel slot.
pub const SCALED_BACKGROUND_MESHES: [&[u8]; SLOTS] = [
    b"Interface\\NeuroNet\\NavMap\\NewNavMap\\navmap_background.cmp",
    b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp",
    b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp",
    b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp",
    b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp",
    b"Interface\\NeuroNet\\Chat\\CHAT_background.cmp",
    b"Interface\\intro\\objects\\MULTI_attentionreq'd.cmp",
];

/// The info-card layout's "ScaledBackground" mesh.
const INFO_CARD_BACKGROUND: &[u8] = b"Interface\\NeuroNet\\Inventory\\INV_biginforcard_center.cmp";

/// The info-card layout's scale (0.05).
const INFO_CARD_SCALE: f32 = f(0x3d4c_cccd);

/// The window class each panel id opens; `None` for 0x64 and every id
/// outside 0x63..0x6a.
#[must_use]
pub fn panel_window_name(panel_id: i32) -> Option<&'static [u8]> {
    match panel_id {
        0x63 => Some(b"NeuroNetNavMap"),
        0x66 => Some(b"NN_Inventory"),
        0x67 => Some(b"NeuroNetStoryStar"),
        0x65 => Some(b"NN_PlayerInfo"),
        0x6a => Some(b"NN_Help"),
        0x68 => Some(b"ChatControl"),
        0x69 => Some(b"NN_GroupControl"),
        _ => None,
    }
}

/// What the client's globals tell the bar: `G_bNnScreenUp`,
/// `IsClientLocationInTransition()` and a docked player (the player's
/// base). The cursor, the server tick and the player's object are read
/// from the interface's services.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarGates {
    pub nn_screen_up: bool,
    pub in_transition: bool,
    pub docked: bool,
    /// `G_NavMapRequestedSystem != 0`: the navigation map has a pending
    /// focus, which `NavMapPostPendingOpen` opens the map for.
    pub navmap_requested: bool,
}

/// The owner's make of a panel's window (`WinFactoryCreate(name, name,
/// button, 0)` in `OnScaleFinished`, whose window reads the client's state
/// in `Create`): the window for `panel_id` under the bar's button `button`,
/// named as [`panel_window_name`]; `None` when it cannot be made.
pub trait PanelMaker {
    fn make(&mut self, ui: &mut Ui, panel_id: i32, button: NodeId) -> Option<NodeId>;
}

/// The window (`NN_MainButton`'s `WinControl` face and its state).
pub struct NnMainButton {
    pub control: WinControl,
    /// `SinglePlayer()` when `Create` runs: five pairs and the
    /// "HUD_nnbox5" background, or seven and "HUD_nnbox7".
    pub single_player: bool,
    /// `+0x3b4` "NNBackground".
    pub background: Option<NodeId>,
    /// `+0x3b8 Buttons`, in slot order: nav map, inventory, mission log,
    /// player info, help, chat, group (`+0x370..+0x388` by name).
    pub buttons: [Option<NodeId>; SLOTS],
    /// `+0x3d4 Roots`, the buttons' "Root" twins in the same order.
    pub roots: [Option<NodeId>; SLOTS],
    pub open_target: [Vector; SLOTS],
    pub panel_origin: [Vector; SLOTS],
    pub panel_scale: [f32; SLOTS],
    pub background_position: [Vector; SLOTS],
    /// `+0x3a8`, `+0x3ac`, `+0x3b0`: the open button, its panel id and
    /// its saved tool tip.
    pub open_button: Option<NodeId>,
    pub open_panel_id: i32,
    pub saved_tooltip: i32,
    /// `+0x508` "ScaledBackground".
    pub scaled_background: Option<NodeId>,
    /// `+0x50c..+0x518`: the closing button, its panel id, its saved tool
    /// tip and its slide start.
    pub closing_button: Option<NodeId>,
    pub closing_panel_id: i32,
    pub closing_tooltip: i32,
    pub closing_start: Vector,
    /// `+0x524`, `+0x528`: the queued button and panel id.
    pub queued_button: Option<NodeId>,
    pub queued_panel_id: i32,
    /// `+0x52c..+0x52f`.
    pub info_card_layout: bool,
    pub inventory_after_dealer: bool,
    pub inventory_with_dealer: bool,
    pub force_mission_log: bool,
    /// `ButtonMover` (+0x330) and `ButtonScaler` (+0x350).
    pub mover: ButtonMover,
    pub scaler: ButtonScaler,
    /// The client's state the gates read.
    pub gates: BarGates,
    /// `G_bNnKeepPanelOpen`.
    pub keep_panel_open: bool,
    /// The owner's make of the panel windows.
    pub maker: Option<Box<dyn PanelMaker>>,
}

impl Default for NnMainButton {
    /// `NN_MainButton::NN_MainButton`: everything zero (the reference
    /// leaves the tables to `Create`), single player.
    fn default() -> Self {
        Self {
            control: WinControl::default(),
            single_player: true,
            background: None,
            buttons: [None; SLOTS],
            roots: [None; SLOTS],
            open_target: [Vector::ZERO; SLOTS],
            panel_origin: [Vector::ZERO; SLOTS],
            panel_scale: [0.0; SLOTS],
            background_position: [Vector::ZERO; SLOTS],
            open_button: None,
            open_panel_id: 0,
            saved_tooltip: 0,
            scaled_background: None,
            closing_button: None,
            closing_panel_id: 0,
            closing_tooltip: 0,
            closing_start: Vector::ZERO,
            queued_button: None,
            queued_panel_id: 0,
            info_card_layout: false,
            inventory_after_dealer: false,
            inventory_with_dealer: false,
            force_mission_log: false,
            mover: ButtonMover::default(),
            scaler: ButtonScaler::default(),
            gates: BarGates::default(),
            keep_panel_open: false,
            maker: None,
        }
    }
}

/// The reference's panel-id switch: 0x66 -> 1, 0x67 -> 2, 0x65 -> 3,
/// 0x6a -> 4, 0x68 -> 5, 0x69 -> 6, anything else -> 0.
#[must_use]
pub fn panel_slot(panel_id: i32) -> usize {
    match panel_id {
        0x66 => 1,
        0x67 => 2,
        0x65 => 3,
        0x6a => 4,
        0x68 => 5,
        0x69 => 6,
        _ => 0,
    }
}

/// The group button's meshes, by `SetGroupButtonMesh`'s mode: none waits, a
/// request for a trade, an invitation to a group.
const GROUP_MESHES: [&[u8]; 3] = [
    b"interface\\NeuroNet\\icons\\NN_request.3db",
    b"interface\\NeuroNet\\icons\\NN_traderequest.3db",
    b"interface\\NeuroNet\\icons\\NN_grouprequest.3db",
];

/// `SetGroupButtonAlert` and `SetGroupButtonMesh`: the group button and its
/// root red with the request's icon while one waits (`Some`, true for a
/// trade's), plain otherwise.
/// Nothing without the buttons (single player).
pub fn set_group_request(ui: &mut Ui, waits: Option<bool>) {
    let mesh = GROUP_MESHES[match waits {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    }];
    for name in [&b"NNGroupButton"[..], b"NNGroupButtonRoot"] {
        let Some(id) = ui.find_by_name(name) else {
            continue;
        };
        let red = neuron_client::ui::pulse::palette::RED.to_le_bytes();
        ui.property(id, Property::Colour(red, waits.is_some()));
        ui.with_widget(id, (), |w, ui| {
            let Some(control) = w.win_control_mut() else {
                return;
            };
            // The mesh keeps the old one's place, turn and scale.
            let transform = control.mesh.as_ref().map(|m| m.transform());
            if base::set_mesh(ui, id, control, mesh, b"")
                && let (Some(mesh), Some(transform)) = (control.mesh.as_mut(), transform)
            {
                mesh.set_transform(transform);
            }
        });
    }
}

/// `NnMainButtonCreatePair`: the plain button at (x, 0.459, -1.25) with
/// no tool tip and no command, its rest offset there, hidden; then the
/// root with the tool tip and the command, spinning (property 0x36 = 1).
fn create_pair(ui: &mut Ui, bar: NodeId, pair: &Pair) -> (Option<NodeId>, Option<NodeId>) {
    let &(name, root_name, mesh, x, tooltip, command) = pair;
    let position = v(x, 0x3eeb_020c, 0xbfa0_0000);
    let half_extents = v(0x3c93_74bc, 0x3c93_74bc, 0);
    let init = ButtonInit {
        sound: Some(SELECT_SOUND),
        position,
        half_extents,
        ..ButtonInit::default()
    };
    let button = create_button_control(ui, bar, name, Some(mesh), &init);
    if let Some(button) = button {
        if let Some(b) = ui.widget_mut::<ButtonWidget>(button) {
            b.button.control.home_offset = position;
        }
        if let Some(n) = ui.node_mut(button) {
            n.flags &= !(ACTIVE | VISIBLE);
        }
    }
    let root_init = ButtonInit {
        tooltip,
        command,
        ..init
    };
    let root = create_button_control(ui, bar, root_name, Some(mesh), &root_init);
    if let Some(root) = root {
        ui.property(root, Property::Other(0x36, 1, 0));
    }
    (button, root)
}

/// The children `Create` makes, in its order.
#[derive(Default)]
struct Children {
    background: Option<NodeId>,
    buttons: [Option<NodeId>; SLOTS],
    roots: [Option<NodeId>; SLOTS],
}

impl Children {
    fn create(ui: &mut Ui, id: NodeId, single_player: bool) -> Self {
        // "NNBackground": no wire render, no clear render.
        let (mesh, offset): (&[u8], Vector) = if single_player {
            (
                b"Interface\\HUD\\HUD_nnbox5.cmp",
                v(0x3ece_5604, 0x3ebb_645a, 0xbf80_0000),
            )
        } else {
            (
                b"Interface\\HUD\\HUD_nnbox7.cmp",
                v(0x3eb9_5810, 0x3ebb_645a, 0xbf80_0000),
            )
        };
        let background = create_static_control(
            ui,
            id,
            b"NNBackground",
            Some(mesh),
            &StaticInit {
                offset,
                no_wire_render: true,
                no_clear_render: true,
                ..StaticInit::default()
            },
        );
        let mut made = Self {
            background,
            ..Self::default()
        };
        // Slots 0 to 4 are the common pairs in `Create`'s order; chat and
        // group take slots 5 and 6, null in single player.
        for (slot, pair) in COMMON_PAIRS.iter().enumerate() {
            (made.buttons[slot], made.roots[slot]) = create_pair(ui, id, pair);
        }
        if !single_player {
            for (slot, pair) in MULTIPLAYER_PAIRS.iter().enumerate() {
                (made.buttons[5 + slot], made.roots[5 + slot]) = create_pair(ui, id, pair);
            }
        }
        made
    }
}

fn shown(ui: &Ui, id: Option<NodeId>) -> bool {
    id.and_then(|i| ui.node(i))
        .is_some_and(|n| n.flags & VISIBLE != 0)
}

fn flags_or(ui: &mut Ui, id: Option<NodeId>, bits: u8) {
    if let Some(n) = id.and_then(|i| ui.node_mut(i)) {
        n.flags |= bits;
    }
}

fn flags_clear(ui: &mut Ui, id: Option<NodeId>, bits: u8) {
    if let Some(n) = id.and_then(|i| ui.node_mut(i)) {
        n.flags &= !bits;
    }
}

impl NnMainButton {
    /// Either animation runs.
    fn animating(&self) -> bool {
        self.mover.is_active() || self.scaler.is_active()
    }

    /// `HudIsMousePickBlocked`: a NeuroNet screen up, no cursor drawn, the
    /// server tick held, a location in transition; otherwise blocked only
    /// out of a base without a player object.
    pub fn mouse_pick_blocked(&self, ui: &mut Ui) -> bool {
        if self.gates.nn_screen_up
            || !ui.cursor_drawn
            || ui.services.server_tick_paused()
            || self.gates.in_transition
        {
            return true;
        }
        !self.gates.docked && !ui.services.player_ship()
    }

    /// `OnEvent` (the `Event::Handler` face): the mission log refused only
    /// by the screen, cursor, pause and transition gates, every other id
    /// by the pick block; 0x10 (the cancel stack's close) closes the open
    /// panel, 0x6b toggles the inventory, a panel id opens its panel or
    /// closes it when it is the open one.
    pub fn on_event(&mut self, ui: &mut Ui, id: NodeId, msg: u32) -> bool {
        if msg == 0x67 {
            if self.gates.nn_screen_up
                || !ui.cursor_drawn
                || ui.services.server_tick_paused()
                || self.gates.in_transition
            {
                return false;
            }
        } else if self.mouse_pick_blocked(ui) {
            return false;
        }
        match msg {
            // `StoryStarRequeueLastObjective`: the client's story star
            // lists, served as this returns.
            0x6e => {
                ui.request(crate::client::ClientRequest::RequeueLastObjective);
                true
            }
            0x10 => {
                self.close_panel(ui, id);
                true
            }
            0x6b => {
                if self.open_button.is_some() && self.open_button == self.buttons[1] {
                    self.close_panel(ui, id);
                    return true;
                }
                self.inventory_after_dealer = false;
                if let Some(button) = self.buttons[1] {
                    self.open_panel(ui, id, button, 0x66);
                }
                true
            }
            0x63 | 0x65 | 0x66 | 0x67 | 0x68 | 0x69 | 0x6a => {
                let panel_id = msg.cast_signed();
                let button = self.buttons[panel_slot(panel_id)];
                let dealer = ui.find_by_name(b"NN_Dealer").is_some();
                if button.is_some() && self.open_button == button {
                    if dealer {
                        self.inventory_after_dealer = true;
                    }
                    self.close_panel(ui, id);
                    return true;
                }
                self.inventory_after_dealer = false;
                self.inventory_with_dealer = false;
                if dealer && self.animating() {
                    self.inventory_with_dealer = true;
                    return false;
                }
                if let Some(button) = button {
                    self.open_panel(ui, id, button, panel_id);
                }
                true
            }
            _ => false,
        }
    }

    /// `OpenPanel(button, panel_id)`: nothing while a NeuroNet screen is up
    /// (unless queued) or an animation runs, or for the open button; with
    /// another panel open this one is queued and that one closed;
    /// otherwise the button shown and slid from its rest offset to the
    /// slot's open target, the bar on the cancel stack.
    pub fn open_panel(&mut self, ui: &mut Ui, id: NodeId, button: NodeId, panel_id: i32) {
        if self.queued_button.is_none() && self.gates.nn_screen_up {
            return;
        }
        if self.animating() {
            return;
        }
        // An open trade ends: the server told, its window closed.
        if let Some(trade) = super::trade::find(ui) {
            ui.request(crate::client::ClientRequest::TerminateTrade);
            super::trade::close(ui, trade);
        }
        if Some(button) == self.open_button {
            return;
        }
        // `NavBarCloseService(true)`: the navigation bar's open service tab.
        crate::base::nav_services::close_open_service(ui, true);
        if self.open_button.is_some() {
            self.queued_panel_id = panel_id;
            self.queued_button = Some(button);
            self.close_panel(ui, id);
            return;
        }
        ui.services.play_or_rewind_ui_sound_slot(0x1b);
        flags_or(ui, Some(button), ACTIVE | VISIBLE);
        self.mover.start(ANIM_SECONDS);
        let target = if self.info_card_layout {
            v(0, 0xbd99_999a, 0xbfa0_0000)
        } else {
            self.open_target[panel_slot(panel_id)]
        };
        let home = ui
            .win_control(button)
            .map_or(Vector::ZERO, |c| c.home_offset);
        self.mover.add_button(Some(button), home, target);
        self.open_button = Some(button);
        self.open_panel_id = panel_id;
        ui.services.push_cancel_handler(id, 0);
        self.update_root_highlights(ui);
    }

    /// `ClosePanel`: nothing while an animation runs or no panel is open;
    /// the closing button, its slide start and tool tip remembered, the
    /// panel window's slot 23 0xEF02, a full-size background shrunk to
    /// the slot's scale.
    pub fn close_panel(&mut self, ui: &mut Ui, id: NodeId) {
        if self.animating() || self.open_button.is_none() {
            return;
        }
        let Some(name) = panel_window_name(self.open_panel_id) else {
            return;
        };
        ui.services.play_or_rewind_ui_sound_slot(0x1b);
        self.closing_button = self.open_button;
        self.closing_panel_id = self.open_panel_id;
        self.closing_tooltip = self.saved_tooltip;
        self.closing_start = if self.info_card_layout {
            v(0, 0xbd99_999a, 0xbfa0_0000)
        } else {
            self.open_target[panel_slot(self.open_panel_id)]
        };
        if let Some(window) = ui.find_by_name(name) {
            ui.lend(id, self, |ui| {
                let _ = ui.send_broadcast(window, 0xef02, 0, 0);
            });
        }
        self.make_scaled_background(ui, id, 1.0);
        self.scaler.start(ANIM_SECONDS);
        let scale = if self.info_card_layout {
            INFO_CARD_SCALE
        } else {
            self.panel_scale[panel_slot(self.closing_panel_id)]
        };
        self.scaler.add_button(self.scaled_background, 1.0, scale);
        self.open_button = None;
        self.update_root_highlights(ui);
    }

    /// `OnMoveFinished`: a running scale finished first; a closing button
    /// back home hidden; an arrived open button grows the background from
    /// the slot's scale; otherwise the background dropped and a queued
    /// panel opened.
    fn on_move_finished(&mut self, ui: &mut Ui, id: NodeId) {
        if self.scaler.is_active() {
            self.on_scale_finished(ui, id);
        }
        if self.closing_button.is_some() {
            flags_clear(ui, self.closing_button, ACTIVE | VISIBLE);
            self.closing_button = None;
            self.update_root_highlights(ui);
        }
        if self.open_button.is_some() {
            let scale = if self.info_card_layout {
                INFO_CARD_SCALE
            } else {
                self.panel_scale[panel_slot(self.open_panel_id)]
            };
            self.make_scaled_background(ui, id, scale);
            self.scaler.start(ANIM_SECONDS);
            self.scaler.add_button(self.scaled_background, scale, 1.0);
            return;
        }
        if let Some(background) = self.scaled_background.take() {
            ui.delete_tree(background);
        }
        if let Some(button) = self.queued_button {
            self.open_panel(ui, id, button, self.queued_panel_id);
            self.queued_button = None;
        }
    }

    /// `OnScaleFinished`: a closed panel's button slides home with its
    /// tool tip back and the bar leaves the cancel stack; an open panel's
    /// window is made under its button (or moved there), the button placed
    /// at the slot's origin, the window's slot 23 0xEF01, shown, and the
    /// bar on the cancel stack.
    fn on_scale_finished(&mut self, ui: &mut Ui, id: NodeId) {
        if let Some(closing) = self.closing_button {
            if let Some(background) = self.scaled_background.take() {
                ui.delete_tree(background);
            }
            if !self.mover.is_active() {
                self.mover.start(ANIM_SECONDS);
            }
            ui.set_position(closing, Vector::ZERO);
            let home = ui
                .win_control(closing)
                .map_or(Vector::ZERO, |c| c.home_offset);
            self.mover
                .add_button(Some(closing), self.closing_start, home);
            if let Some(c) = ui.win_control_mut(closing) {
                c.tooltip_ids = self.closing_tooltip;
            }
            ui.services.remove_cancel_handler(id, 0);
            return;
        }
        let Some(open) = self.open_button else {
            return;
        };
        if (self.open_panel_id != 0x66 || self.info_card_layout)
            && let Some(background) = self.scaled_background.take()
        {
            ui.delete_tree(background);
        }
        self.info_card_layout = false;
        let Some(name) = panel_window_name(self.open_panel_id) else {
            return;
        };
        if !self.force_mission_log && self.gates.nn_screen_up {
            flags_clear(ui, Some(open), ACTIVE | VISIBLE);
            self.open_button = None;
            self.update_root_highlights(ui);
            return;
        }
        let panel_id = self.open_panel_id;
        let window = match ui.find_by_name(name) {
            Some(window) => {
                ui.reparent(window, Some(open));
                Some(window)
            }
            None => {
                let mut maker = self.maker.take();
                let mut made = None;
                ui.lend(id, self, |ui| {
                    made = match maker.as_mut() {
                        Some(m) => m.make(ui, panel_id, open),
                        None => {
                            ui.create_by_class(Some(name), name, Some(open), &mut Payload::None)
                        }
                    };
                });
                self.maker = maker;
                made
            }
        };
        if let Some(c) = ui.win_control_mut(open) {
            self.saved_tooltip = c.tooltip_ids;
            c.tooltip_ids = 0;
        }
        let Some(window) = window else {
            return;
        };
        ui.set_position(open, self.panel_origin[panel_slot(panel_id)]);
        ui.lend(id, self, |ui| {
            if panel_id == 0x66 {
                // `NnInventory::Slot23(0xEF01)`.
                crate::neuronet::inventory::open_window(ui, window);
            } else {
                let _ = ui.send_broadcast(window, 0xef01, 0, 0);
            }
        });
        flags_or(ui, Some(window), ACTIVE | VISIBLE);
        ui.services.play_or_rewind_ui_sound_slot(2);
        ui.services.push_cancel_handler(id, 0);
        self.update_root_highlights(ui);
    }

    /// `MakeScaledBackground(scale)`: the "ScaledBackground" (the slot's
    /// mesh at its position, or the info card) remade, its instance's
    /// rotation the identity scaled by `scale` at its translation.
    fn make_scaled_background(&mut self, ui: &mut Ui, id: NodeId, scale: f32) {
        if let Some(background) = self.scaled_background.take() {
            ui.delete_tree(background);
        }
        let slot = panel_slot(self.open_panel_id);
        let (mesh, offset): (&[u8], Vector) = if self.info_card_layout {
            (INFO_CARD_BACKGROUND, v(0, 0xbdb0_20c5, 0xbfa4_dd2f))
        } else {
            (
                SCALED_BACKGROUND_MESHES[slot],
                self.background_position[slot],
            )
        };
        let mut made = None;
        ui.lend(id, self, |ui| {
            made = create_static_control(
                ui,
                id,
                b"ScaledBackground",
                Some(mesh),
                &StaticInit {
                    offset,
                    no_wire_render: true,
                    no_clear_render: true,
                    ..StaticInit::default()
                },
            );
        });
        self.scaled_background = made;
        // It grows into the frame of the panel in the middle
        // (`IsCentredChild`).
        if let Some(n) = made.and_then(|b| ui.node_mut(b)) {
            n.anchor = Anchor::Centre;
        }
        let Some(mesh) = made
            .and_then(|b| ui.win_control_mut(b))
            .and_then(|c| c.mesh.as_mut())
        else {
            return;
        };
        let translation = mesh.transform().translation;
        let rotation = Matrix::from_rows(
            Matrix::IDENTITY
                .m
                .map(|row| row.map(|x| r32(f64::from(x) * f64::from(scale)))),
        );
        mesh.set_transform(Transform {
            rotation,
            translation,
        });
    }

    /// `UpdateRootHighlights`: each root lit (property 0xC) while its
    /// button is the open or the closing one.
    fn update_root_highlights(&self, ui: &mut Ui) {
        for slot in 0..SLOTS {
            let Some(root) = self.roots[slot] else {
                continue;
            };
            let button = self.buttons[slot];
            let lit =
                button.is_some() && (button == self.open_button || button == self.closing_button);
            ui.property(root, Property::Other(0xc, usize::from(lit), 0));
        }
        self.sync_anchors(ui);
    }

    /// `NeuroNetShare` (`hud_widescreen.cpp`): on a wide surface the bar
    /// sits at the right edge. The button that opens a panel leaves the
    /// edge with its slide, so that the panel under it stands in the
    /// middle, and a closing one goes back to it. The reference asks at
    /// each call; here the share is set as the state changes.
    fn sync_anchors(&self, ui: &mut Ui) {
        let progress = if self.mover.is_active() && self.mover.duration > 0.0 {
            Some(self.mover.elapsed / self.mover.duration)
        } else {
            None
        };
        for button in self.buttons.into_iter().flatten() {
            let share = if self.open_button == Some(button) {
                Anchor::Edge(progress.map_or(0.0, |p| 1.0 - p))
            } else if self.closing_button == Some(button) {
                Anchor::Edge(progress.unwrap_or(0.0))
            } else {
                Anchor::Inherit
            };
            if let Some(n) = ui.node_mut(button) {
                n.anchor = share;
            }
        }
    }

    /// `HasActivePanel`.
    #[must_use]
    pub fn has_active_panel(&self) -> bool {
        self.open_button.is_some()
    }
}

/// A double expression stored to a `float` (T11).
#[allow(clippy::cast_possible_truncation)]
fn r32(x: f64) -> f32 {
    x as f32
}

impl Widget for NnMainButton {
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
    /// `NN_MainButton::Create`: the background, the icon pairs, the nine
    /// events, the slot tables, then `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        // The children are made with the window back in its node, so that
        // they find it as their parent control.
        let single_player = self.single_player;
        let mut made = Children::default();
        ui.lend(id, self, |ui| {
            made = Children::create(ui, id, single_player)
        });
        self.background = made.background;
        self.buttons = made.buttons;
        self.roots = made.roots;
        for msg in EVENTS {
            ui.services.register_event(id, msg);
        }
        self.open_target = OPEN_TARGET;
        self.panel_origin = PANEL_ORIGIN;
        self.background_position = BACKGROUND_POSITION;
        self.panel_scale = PANEL_SCALE;
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NN_MainButton::Update` after the forced mission log (the client's,
    /// `open_forced_mission_log`): the base update, the slide and the scale
    /// (with their finish handlers), the story star's tick (the client's,
    /// asked as `StoryStarTick` is called: decision O70), then the
    /// inventory re-open once the dealer window has gone, or while it is
    /// still there. The voice queue runs in the client (D2022).
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        let dt = ui.frame_time;
        if self.mover.update(ui, dt) {
            self.on_move_finished(ui, id);
        }
        if self.scaler.update(ui, dt) {
            self.on_scale_finished(ui, id);
        }
        self.sync_anchors(ui);
        ui.request(crate::client::ClientRequest::StoryStarTick);
        for after in [true, false] {
            let flag = if after {
                self.inventory_after_dealer
            } else {
                self.inventory_with_dealer
            };
            if flag
                && !self.mouse_pick_blocked(ui)
                && ui.find_by_name(b"NN_Dealer").is_some() != after
                && !self.animating()
            {
                if after {
                    self.inventory_after_dealer = false;
                } else {
                    self.inventory_with_dealer = false;
                }
                ui.post_command(0x66);
            }
        }
    }
    /// `NN_MainButton::Draw`: with the HUD's pick blocked (and no NeuroNet
    /// screen) the open panel closes and nothing draws; nothing under the
    /// letterbox, or with a NeuroNet screen up and no panel open; then the
    /// children in list order, the closing button skipped while the
    /// background shrinks and the arrived open button drawing only its
    /// children; then `NavMapPostPendingOpen`, which posts 0x63 while the
    /// map has a pending focus.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if self.mouse_pick_blocked(ui)
            && !self.gates.nn_screen_up
            && !crate::base::base_walk::draws_interface(ui)
        {
            if self.open_button.is_some() && !self.mover.is_active() && !self.keep_panel_open {
                self.close_panel(ui, id);
            }
            return;
        }
        if ui.services.letterbox_visible() && !self.force_mission_log {
            return;
        }
        if self.gates.nn_screen_up && self.open_button.is_none() {
            return;
        }
        for child in ui.children(id) {
            if Some(child) == self.closing_button && self.scaler.is_active() {
                continue;
            }
            if Some(child) == self.open_button && !self.mover.is_active() {
                ui.draw_children(child, host);
            } else if shown(ui, Some(child)) {
                ui.draw_node(child, host);
            }
        }
        // `NavMapPostPendingOpen`: a pending focus opens the map (0x63).
        if self.gates.navmap_requested {
            ui.post_command(0x63);
        }
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_MainButton::SetProperty`: 0x4F swallowed while an animation
    /// runs; the rest `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if matches!(property, Property::ChildToolTip(_)) && self.animating() {
            return 1;
        }
        base::property(ui, id, self, property)
    }
}

fn single_player_bar() -> Box<dyn Widget> {
    Box::new(NnMainButton::default())
}

fn multiplayer_bar() -> Box<dyn Widget> {
    Box::new(NnMainButton {
        single_player: false,
        ..NnMainButton::default()
    })
}

/// `WINFACTORY<NN_MainButton>`. The factory's constructor takes no
/// argument, so the class makes the single-player bar; [`system_init`]
/// shadows it with the multiplayer one around a multiplayer create.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, single_player_bar);
}

/// Whether `window` is a live NeuroNet bar (`G_NnMainButton != 0`).
#[must_use]
pub fn exists(ui: &Ui, window: Option<NodeId>) -> bool {
    window.is_some_and(|id| ui.widget::<NnMainButton>(id).is_some())
}

/// `NnSystemInit`'s window: nothing while the bar exists (`G_NnMainButton`
/// set); otherwise, with `create_main_button`, `WinFactoryCreate(
/// "NN_MainButton", "NN_MainButton", 0, 0)` into `window`.
/// `single_player` is `SinglePlayer()`.
///
/// Left out, as the other subsystems' parts of `NnSystemInit`: the story
/// star's `G_bNnStoryStarKeepPending = 0` (the story star), the
/// KnowledgeMap and InfocardMap singletons (`KnowledgeMapCreate`,
/// `InfocardMapCreate`, the NeuroNet's info-card data, which come with the
/// panels that read them) and `NnVoiceInit` (the NeuroNet voice queue,
/// which comes with the client's audio). None of them makes a window.
pub fn system_init(
    ui: &mut Ui,
    window: &mut Option<NodeId>,
    create_main_button: bool,
    single_player: bool,
) {
    if exists(ui, *window) {
        return;
    }
    *window = None;
    if !create_main_button {
        return;
    }
    if !single_player {
        ui.factory.register(CLASS_NAME, multiplayer_bar);
    }
    *window = ui.create_by_class(Some(CLASS), CLASS, None, &mut Payload::None);
    if let Some(n) = window.and_then(|id| ui.node_mut(id)) {
        n.anchor = Anchor::Edge(1.0);
    }
    if !single_player {
        ui.factory.unregister(CLASS_NAME);
    }
}

/// `NN_MainButton::OnEvent` on the bar `id` (the HUD dispatcher's call).
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    ui.with_widget(id, false, |w, ui| {
        w.as_any_mut()
            .downcast_mut::<NnMainButton>()
            .is_some_and(|bar| bar.on_event(ui, id, msg))
    })
}

/// `HudIsMousePickBlocked` as the bar `window` reads it (true without a
/// bar).
pub fn mouse_pick_blocked(ui: &mut Ui, window: Option<NodeId>) -> bool {
    let Some(id) = window else {
        return true;
    };
    ui.with_widget(id, true, |w, ui| {
        w.as_any_mut()
            .downcast_mut::<NnMainButton>()
            .is_none_or(|bar| bar.mouse_pick_blocked(ui))
    })
}

/// The bar's gates (`window`'s; the defaults without a bar).
#[must_use]
pub fn gates(ui: &Ui, window: Option<NodeId>) -> BarGates {
    window
        .and_then(|id| ui.widget::<NnMainButton>(id))
        .map_or_else(BarGates::default, |bar| bar.gates)
}

/// The client's state the bar's gates read, set before its frame.
pub fn set_gates(ui: &mut Ui, window: Option<NodeId>, gates: BarGates) {
    if let Some(bar) = window.and_then(|id| ui.widget_mut::<NnMainButton>(id)) {
        bar.gates = gates;
    }
}

/// `G_NavMapRequestedSystem` changed between the frames' [`set_gates`]:
/// the reference's global is set by `NavMapRequestFocus` and cleared by
/// the map's `InitialShow` at once, so the bar's next draw posts the map's
/// open (0x63) only while the request still waits. Without this, the frame
/// the map first shows would post again and the post would close it.
pub fn set_navmap_requested(ui: &mut Ui, window: Option<NodeId>, requested: bool) {
    if let Some(bar) = window.and_then(|id| ui.widget_mut::<NnMainButton>(id)) {
        bar.gates.navmap_requested = requested;
    }
}

/// The owner's make of the panel windows.
pub fn set_panel_maker(ui: &mut Ui, window: Option<NodeId>, maker: Box<dyn PanelMaker>) {
    if let Some(bar) = window.and_then(|id| ui.widget_mut::<NnMainButton>(id)) {
        bar.maker = Some(maker);
    }
}

/// `NnMainButtonHasActivePanel`.
#[must_use]
pub fn has_active_panel(ui: &Ui, window: Option<NodeId>) -> bool {
    window
        .and_then(|id| ui.widget::<NnMainButton>(id))
        .is_some_and(NnMainButton::has_active_panel)
}

/// `NN_MainButton::ResetPanel` on the bar (`G_NnMainButton`, found by its
/// name): the open button hidden and forgotten, the scaled background
/// deleted, then the mover's `Finish`, which jumps a running slide to its
/// end and runs its finish handler. The panel's window stays.
pub fn reset_panel(ui: &mut Ui) {
    let Some(bar) = ui.find_by_name(CLASS) else {
        return;
    };
    let Some((open, background)) = ui
        .widget_mut::<NnMainButton>(bar)
        .map(|b| (b.open_button.take(), b.scaled_background.take()))
    else {
        return;
    };
    if let Some(n) = open.and_then(|id| ui.node_mut(id)) {
        n.flags &= 0xfc;
    }
    if let Some(background) = background {
        ui.delete_tree(background);
    }
    // `ButtonMover::Finish`: a running slide ends at once, with its
    // finish handler.
    ui.with_widget(bar, (), |w, ui| {
        if let Some(b) = w.as_any_mut().downcast_mut::<NnMainButton>()
            && b.mover.finish(ui)
        {
            b.on_move_finished(ui, bar);
        }
    });
}

/// `G_bNnKeepPanelOpen`: the bar's flag (found by its name), false
/// without a bar.
#[must_use]
pub fn keep_panel_open(ui: &Ui) -> bool {
    ui.find_by_name(CLASS)
        .and_then(|bar| ui.widget::<NnMainButton>(bar))
        .is_some_and(|b| b.keep_panel_open)
}

/// `G_bNnKeepPanelOpen` on the bar (found by its name): the forced
/// mission log keeps the bar's panel from closing.
pub fn set_keep_panel_open(ui: &mut Ui, keep: bool) {
    if let Some(b) = ui
        .find_by_name(CLASS)
        .and_then(|bar| ui.widget_mut::<NnMainButton>(bar))
    {
        b.keep_panel_open = keep;
    }
}

/// `NN_MainButton::GetForceMissionLog` on the bar (found by its name).
#[must_use]
pub fn force_mission_log(ui: &Ui) -> bool {
    ui.find_by_name(CLASS)
        .and_then(|bar| ui.widget::<NnMainButton>(bar))
        .is_some_and(|b| b.force_mission_log)
}

/// `NnMainButtonOnModalOpen`: the bar's `ClosePanel` (`G_NnMainButton`,
/// found by its name); nothing without a bar.
pub fn on_modal_open(ui: &mut Ui) {
    let Some(bar) = ui.find_by_name(CLASS) else {
        return;
    };
    ui.with_widget(bar, (), |w, ui| {
        if let Some(b) = w.as_any_mut().downcast_mut::<NnMainButton>() {
            b.close_panel(ui, bar);
        }
    });
}

/// `NnMainButtonSetPanelOrigin(panel_id, origin)` and
/// `G_NnMainButton->SetInfoCardLayout()` (`NnInventoryOpenDealer`'s): the
/// panel's origin, where its button sits once open, and the info-card
/// layout for the bar's next open.
pub fn set_dealer_layout(ui: &mut Ui, panel_id: i32, origin: Vector) {
    set_panel_origin(ui, panel_id, origin);
    if let Some(b) = ui
        .find_by_name(CLASS)
        .and_then(|bar| ui.widget_mut::<NnMainButton>(bar))
    {
        b.info_card_layout = true;
    }
}

/// `NnMainButtonSetPanelOrigin(panel_id, origin)`: where the panel's
/// button sits once open; nothing without a bar.
pub fn set_panel_origin(ui: &mut Ui, panel_id: i32, origin: Vector) {
    if let Some(b) = ui
        .find_by_name(CLASS)
        .and_then(|bar| ui.widget_mut::<NnMainButton>(bar))
    {
        b.panel_origin[panel_slot(panel_id)] = origin;
    }
}

/// The bar's state once its open of the panel `panel_id` under `button`
/// has finished, for an open that the bar's animation did not run
/// (the dealer's, [`super::inventory::panel_opened`], D1135): the panel's
/// origin (`NnMainButtonSetPanelOrigin`), the open button and panel, the
/// bar on the cancel stack and the root icons' highlights, so the bar's
/// `ClosePanel` (its close button, `USER_CANCEL`) closes the panel.
pub fn panel_marked_open(ui: &mut Ui, button: NodeId, panel_id: i32, origin: Vector) {
    let Some(bar) = ui.find_by_name(CLASS) else {
        return;
    };
    ui.with_widget(bar, (), |w, ui| {
        if let Some(b) = w.as_any_mut().downcast_mut::<NnMainButton>() {
            b.open_target[panel_slot(panel_id)] = origin;
            if b.open_button.is_none() {
                b.open_button = Some(button);
                b.open_panel_id = panel_id;
                ui.services.push_cancel_handler(bar, 0);
                b.update_root_highlights(ui);
            }
        }
    });
}

/// `NN_MainButton::FreeScaledBackground` on the bar (`G_NnMainButton`, found
/// by its name): its "ScaledBackground" deleted.
pub fn free_scaled_background(ui: &mut Ui) {
    let Some(bar) = ui.find_by_name(CLASS) else {
        return;
    };
    let background = ui
        .widget_mut::<NnMainButton>(bar)
        .and_then(|b| b.scaled_background.take());
    if let Some(background) = background {
        ui.delete_tree(background);
    }
}
