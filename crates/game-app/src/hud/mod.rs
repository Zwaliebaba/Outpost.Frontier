//! The HUD's element list (`hud_element_list.cpp`, the reference's
//! `Client\space\HUD.cpp`): the `HUDItem` base every HUD panel derives
//! from, the factory chain the panels register with (`HUDFACTORY<T>`), and
//! `LoadHudElementsFromIni`, which the cockpit's load runs on entering
//! space (`cockpit_load.cpp`).
//!
//! `hud.ini` (the `HUD` key of `[Data]`, `SetHudIniPath`) has a `[HUD]`
//! section (the shape database, the static texture and its blend) and one
//! section per element. Each section is offered to the factories in chain
//! order and the first one whose name matches and that makes an element
//! wins; the element is kept when its `Init` answers true. Most elements
//! are interface windows too: their constructor makes the window and its
//! children (`Create(0, 0)`) and names it, so the windows register in the
//! file's order.
//!
//! The port so far: the chain, the loader, the oracle's `hud` and
//! `huditem` records, the elements in [`FACTORIES`], what they read of the
//! player's ship each frame ([`update_flight`]) and the HUD camera's
//! render pass ([`render`]). The `[HUD]`
//! section's shape database and static texture are kept by name: the
//! HUD's draw, which reads them, comes with the elements' draws.

pub mod button_mover;
pub mod caption;
pub mod comm;
pub mod contact_list;
pub mod core;
pub mod cruise_progress;
pub mod damage_indicator;
pub mod fire;
pub mod hazard;
pub mod known;
pub mod maneuver_input;
pub mod maneuvers;
pub mod receiver;
pub mod reputation;
pub mod shield;
pub mod status;
pub mod steer;
pub mod target;
pub mod target_view;
pub mod targetable_objects;
pub mod visits;
pub mod waypoint;
pub mod weapon_groups;

use neuron_client::ui::tree::{NodeId, Ui};
use neuron_core::ini::IniReader;

use crate::oracle::json::OracleJson;

/// `HUDItem`: what the list keeps of an element.
pub trait HudItem {
    /// `HUDItem::Name` (+0x04), the name the element's constructor sets.
    fn name(&self) -> &[u8];
    /// `typeid(*Item).name()`, for the oracle's `huditem` record.
    fn type_name(&self) -> &'static str;
    /// `ToolTipIds` (+0x30).
    fn tooltip_ids(&self) -> i32 {
        0
    }
    /// Slot 3 `Init`: the element is kept when it answers true.
    fn init(&mut self, _ui: &mut Ui) -> bool {
        true
    }
    /// The interface window the element is, when it is one.
    fn window(&self) -> Option<NodeId> {
        None
    }
    /// Slot `Render(Camera, DeltaSeconds)`, the HUD camera's draw
    /// ([`render`]): nothing for most elements.
    fn render(&mut self, _ui: &mut Ui, _cx: &RenderCx) {}
}

/// What `HudElementListRender` hands each element.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderCx {
    /// `DeltaSeconds`, the capped frame time as a `float`.
    pub dt: f32,
    /// `G_HudTargetPanel`'s window, the target panel whose mode the
    /// contact list follows.
    pub target_panel: Option<NodeId>,
    /// What the targeting reads of the space scene, with a scene.
    pub targeting: Option<targetable_objects::targeting::TargetingInput>,
    /// What the steering arrow reads of the frame.
    pub steer: steer::SteerFrame,
}

/// The space scene the HUD's render reads: the shared world, the player's
/// ship and the listener camera (the active space camera).
pub struct RenderScene<'a> {
    pub world: &'a mut game_sim::object::World,
    pub ship: Option<game_sim::object::ObjHandle>,
    pub listener: neuron_client::ui::camera::Camera,
    /// The active star system (`StarSysGetActiveSystemId`).
    pub system: u32,
    /// The client's object database (the lead markers' bucket; the
    /// waypoint's solar is registered in it).
    pub objects: &'a mut crate::objects::ClientObjects,
    /// The player's visit flags (the targetable objects' captions).
    pub visited: Option<&'a std::collections::BTreeMap<u32, u8>>,
    /// `IsHudRadiationZoneWarningOn` ([`hazard::HazardWarning::radiation`]).
    pub radiation_warning: bool,
    /// The connection's ping in milliseconds
    /// ([`crate::remote::ClientEnd::ping_delay`]); `None` in single player.
    pub ping: Option<u32>,
}

/// What the HUD's render hands the waypoint (`HUD_Waypoint::Render`)
/// besides the scene: the route state, the player's system, and whether
/// the local server's tick is skipped.
#[derive(Debug)]
pub struct WaypointFrame<'a> {
    pub route: waypoint::WaypointRoute<'a>,
    pub system: u32,
    pub paused: bool,
    /// `ResetPlayerWaypointsbaseline` emptied the list since the last
    /// render (its `HudWaypointOnPlayerWaypointsCleared`).
    pub cleared: bool,
}

/// What the waypoint's render gave the client: the target packets for the
/// server, in order, and the voices queued.
#[derive(Debug, Default)]
pub struct RenderOut {
    pub packets: Vec<game_sim::protocol::ToServer>,
    pub voices: u32,
    /// The targetable objects' alert voice lines (`NnVoiceEnqueue(line,
    /// 0)`), queued before the waypoint's.
    pub voice_lines: Vec<u32>,
}

/// `HudStatusIsTurretView` and `HudStatusIsRearView`: the status panel's
/// two views (`+0x5b9`, `+0x5ba`); both false without the panel.
#[must_use]
pub fn status_views(ui: &Ui) -> (bool, bool) {
    ui.registered()
        .find_map(|id| ui.widget::<status::HudStatus>(id))
        .map_or((false, false), |s| (s.state.turret_view, s.state.rear_view))
}

/// `HudElementListRender(Camera, DeltaSeconds)`, which the HUD camera's
/// draw (`HudCameraDraw`) runs when the camera watches an object and the
/// interface and HUD options are on: every element's `Render` in the
/// list's order. The elements' draws (the steering arrow, the waypoint's
/// spin and the targetable objects' brackets) are D1117's; the contact
/// list follows the target panel's mode here.
pub fn render(
    ui: &mut Ui,
    hud: &mut HudElements,
    dt: f32,
    scene: Option<RenderScene<'_>>,
    mut steer: steer::SteerFrame,
    waypoint_frame: Option<WaypointFrame<'_>>,
) -> RenderOut {
    (steer.turret_view, steer.rear_view) = status_views(ui);
    let target_panel = hud
        .items
        .iter()
        .find(|i| i.name() == target::SECTION)
        .and_then(|i| i.window());
    let surface = ui.camera.surface;
    let targetable = hud
        .items
        .iter()
        .find(|i| i.name() == targetable_objects::SECTION)
        .and_then(|i| i.window());
    let mut scene = scene;
    let targeting = scene.as_mut().map(|s| {
        let input = targetable_objects::targeting::TargetingInput::read(
            s.world,
            s.ship,
            &s.listener,
            surface,
        );
        if let Some(window) = targetable {
            targetable_objects::update_aim(ui, window, s, input.player);
        }
        input
    });
    let cx = RenderCx {
        dt,
        target_panel,
        targeting,
        steer,
    };
    let mut out = RenderOut {
        voice_lines: targetable.map_or_else(Vec::new, |w| targetable_objects::take_voices(ui, w)),
        ..RenderOut::default()
    };
    let mut waypoint_frame = waypoint_frame;
    for item in &mut hud.items {
        item.render(ui, &cx);
        if item.name() == waypoint::SECTION
            && let (Some(window), Some(s), Some(f)) =
                (item.window(), scene.as_mut(), waypoint_frame.take())
        {
            let mut host = waypoint::WorldWaypointHost {
                world: &mut *s.world,
                objects: &mut *s.objects,
                ship: s.ship,
                system: f.system,
                route: f.route,
                paused: f.paused,
                packets: Vec::new(),
                voices: 0,
            };
            waypoint::render(ui, window, &mut host, dt, f.cleared);
            if !host.packets.is_empty() {
                target::refresh_labels(ui);
            }
            out.packets.append(&mut host.packets);
            out.voices += host.voices;
        }
    }
    out
}

/// The Targetable_Objects element's aim point (`GetAimPoint`), which the
/// HUD camera's next update fires at; `None` without the element.
#[must_use]
pub fn aim_point(ui: &Ui, hud: &HudElements) -> Option<neuron_core::math::Vector> {
    let window = hud
        .items
        .iter()
        .find(|i| i.name() == targetable_objects::SECTION)
        .and_then(|i| i.window())?;
    ui.widget::<targetable_objects::HudTargetableObjects>(window)
        .map(|t| t.aim_point)
}

/// `HUDFACTORY<T>`: a section name and the element's constructor over the
/// section (`HUDFACTORY<T>::Create`, `operator new` and the constructor).
#[derive(Clone, Copy)]
pub struct HudFactory {
    /// `SectionName`.
    pub section: &'static [u8],
    /// `Create(Reader)`: `None` when the factory makes nothing.
    pub create: fn(&mut IniReader, &mut Ui) -> Option<Box<dyn HudItem>>,
}

impl std::fmt::Debug for HudFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HudFactory")
            .field("section", &String::from_utf8_lossy(self.section))
            .finish_non_exhaustive()
    }
}

/// The factories in chain order. The reference's chain is the order of
/// the static constructors that register them; the section names are all
/// different, so only the elements a section names are made, whatever the
/// order.
pub const FACTORIES: &[HudFactory] = &[
    HudFactory {
        section: core::SECTION,
        create: core::create,
    },
    HudFactory {
        section: maneuvers::SECTION,
        create: maneuvers::create,
    },
    HudFactory {
        section: targetable_objects::SECTION,
        create: targetable_objects::create,
    },
    HudFactory {
        section: receiver::SECTION,
        create: receiver::create,
    },
    HudFactory {
        section: waypoint::SECTION,
        create: waypoint::create,
    },
    HudFactory {
        section: steer::SECTION,
        create: steer::create,
    },
    HudFactory {
        section: damage_indicator::SECTION,
        create: damage_indicator::create,
    },
    HudFactory {
        section: cruise_progress::SECTION,
        create: cruise_progress::create,
    },
    HudFactory {
        section: target::SECTION,
        create: target::create,
    },
    HudFactory {
        section: contact_list::SECTION,
        create: contact_list::create,
    },
    HudFactory {
        section: status::SECTION,
        create: status::create,
    },
];

/// `[HUD]`: what the section gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudConfig {
    /// `shapes`: the shape database's file (`G_HudShapeDB.Load`).
    pub shapes: Option<Vec<u8>>,
    /// `static_txm`: the static texture (`TextureRefLoad`).
    pub static_txm: Option<Vec<u8>>,
    /// `static_blend` (`G_HudStaticBlend`, 2 until a file sets it).
    pub static_blend: i32,
}

impl Default for HudConfig {
    fn default() -> Self {
        Self {
            shapes: None,
            static_txm: None,
            static_blend: 2,
        }
    }
}

/// The element list (`G_HudItemHead` .. `G_HudItemTail`) and the `[HUD]`
/// section's values.
#[derive(Default)]
pub struct HudElements {
    /// The kept elements, in the file's order.
    pub items: Vec<Box<dyn HudItem>>,
    pub config: HudConfig,
}

impl std::fmt::Debug for HudElements {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<String> = self
            .items
            .iter()
            .map(|i| String::from_utf8_lossy(i.name()).into_owned())
            .collect();
        f.debug_struct("HudElements")
            .field("items", &names)
            .field("config", &self.config)
            .finish()
    }
}

/// The HUD's file (`G_HudIniPath`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudIni {
    /// The path as `GetFileSysPath` made it under the data path
    /// (`.\data\interface\hud.ini`), at most 0x103 bytes as
    /// `SetHudIniPath` keeps it, for the warnings and the oracle's `hud`
    /// record.
    pub path: Vec<u8>,
    /// The file relative to the data root, which the interface's services
    /// read.
    pub file: Vec<u8>,
}

/// `LoadClientDataValue`'s `HUD` key (`dataconfig_progress.cpp`): every
/// `HUD` of the engine INI's `[Data]` sections stores its path
/// (`GetFileSysPath`, then `SetHudIniPath`), so the last one counts;
/// `None` without one. The other `[Data]` keys load their own subsystems.
#[must_use]
pub fn hud_ini(engine_ini: &[u8], data_path: &[u8]) -> Option<HudIni> {
    let mut reader = IniReader::new();
    if !reader.open_memory(engine_ini) {
        return None;
    }
    let mut found = None;
    while reader.read_header() {
        if !reader.is_header(b"Data") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"HUD") {
                let file = reader.value_string();
                let mut path = crate::startup_config::file_sys_path(data_path, &file);
                path.truncate(0x103);
                found = Some(HudIni { path, file });
            }
        }
    }
    found
}

/// `kHudCpp`, the warnings' file name.
const HUD_CPP: &str = r"Client\space\HUD.cpp";

/// `LoadHudElementsFromIni`: the file at `path` (`contents`, `None` when
/// it does not open) through `factories`; the warnings go to `warn` in the
/// reference's `FDUMP` text. The caller then resets the mouse flight
/// (`ResetMouseFlightState`, [`crate::player_behavior`]).
pub fn load_hud_elements(
    ui: &mut Ui,
    path: &[u8],
    contents: Option<Vec<u8>>,
    factories: &[HudFactory],
    warn: &mut dyn FnMut(String),
) -> HudElements {
    let mut out = HudElements::default();
    let mut reader = IniReader::new();
    if !contents.is_some_and(|c| reader.open(path, c)) {
        warn(format!(
            "{HUD_CPP}(317) : *** WARNING: hud file not found '{}'\n",
            String::from_utf8_lossy(path)
        ));
        return out;
    }
    if !reader.read_header() {
        return out;
    }
    loop {
        if reader.is_header(b"HUD") {
            while reader.read_value() {
                if reader.is_value(b"shapes") {
                    out.config.shapes = Some(reader.value_string());
                } else if reader.is_value(b"static_txm") {
                    out.config.static_txm = Some(reader.value_string());
                } else if reader.is_value(b"static_blend") {
                    // `get_value_float(0)` (a float), `ftol`.
                    let value = reader.value_float(0) as f32;
                    out.config.static_blend = neuron_core::num::trunc_to_i32(f64::from(value));
                }
            }
        } else {
            let mut item = None;
            for factory in factories {
                if !reader.is_header(factory.section) {
                    continue;
                }
                item = (factory.create)(&mut reader, ui);
                if item.is_some() {
                    break;
                }
            }
            match item {
                None => warn(format!(
                    "{HUD_CPP}(310) : *** WARNING: HUD - unknown INI entry '{}'\n",
                    String::from_utf8_lossy(&reader.header())
                )),
                Some(mut item) => {
                    if item.init(ui) {
                        out.items.push(item);
                    }
                }
            }
        }
        if !reader.read_header() {
            break;
        }
    }
    out
}

/// The tests every HUD handler makes before its commands
/// (`HudIsMousePickBlocked`, `GetPlayerObjRW` a ship).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventGates {
    pub mouse_pick_blocked: bool,
    pub player_ship: bool,
    /// The command record's key went down or the command was posted
    /// (`HudCommandRecord()->Byte18`).
    pub key_down: bool,
    /// `GetClientMouseWheel`: the frame's wheel delta (`G_MouseWheel`).
    pub wheel: i32,
    /// `KeyMapIsCommandHeld` of the four strafe commands (0x85 to 0x88)
    /// at the event ([`crate::hud_events::HudEvents::strafe_held`]).
    pub strafe_held: [bool; 4],
}

/// `HudTargetBase::HitTest`'s gate: the cursor drawn, the player's
/// object there and no letterbox.
pub fn target_base_hit_gate(ui: &mut Ui) -> bool {
    ui.cursor_drawn && ui.services.player_ship() && !ui.services.letterbox_visible()
}

/// `HudTargetBase::HitTest`'s box: while open, the ray scaled to the hit
/// plane's depth inside the box around `center`.
#[must_use]
pub fn target_base_hit_box(
    expanded: bool,
    center: neuron_core::math::Vector,
    half_width: f32,
    half_height: f32,
    ray: neuron_core::math::Vector,
) -> bool {
    if !expanded {
        return false;
    }
    let r = |v: f64| v as f32;
    let hw = f64::from(half_width);
    let hh = f64::from(half_height);
    let scale = f64::from(r(f64::from(center.z) / f64::from(ray.z)));
    let plane_x = r(scale * f64::from(ray.x));
    let plane_y = r(scale * f64::from(ray.y));
    let dx = f64::from(r(f64::from(plane_x) - (f64::from(center.x) - hw)));
    let dy = f64::from(r((f64::from(center.y) + hh) - f64::from(plane_y)));
    dx > 0.0 && dx < hw + hw && dy > 0.0 && hh + hh > dy
}

/// `Event::Handler::OnEvent` of a HUD element at `node`, `None` when the
/// node is not one of the HUD's handlers (the dispatcher,
/// [`crate::hud_events`], asks the others).
pub fn on_event(
    ui: &mut Ui,
    node: NodeId,
    msg: u32,
    record: &neuron_client::ui::services::HudRecord,
    wheel: i32,
    strafe_held: [bool; 4],
) -> Option<bool> {
    if ui
        .widget::<targetable_objects::HudTargetableObjects>(node)
        .is_some()
    {
        return Some(targetable_objects::on_event(ui, node, msg, record));
    }
    if ui.widget::<core::HudCore>(node).is_some() {
        if msg != core::EVENT || contact_list::mouse_pick_blocked(ui) {
            return Some(false);
        }
        toggle_panels(ui, &mut |ui, panel| {
            let _ = on_event(ui, panel, msg, record, wheel, strafe_held);
        });
        return Some(true);
    }
    let is_target = ui.widget::<target::HudTarget>(node).is_some();
    let is_status = ui.widget::<status::HudStatus>(node).is_some();
    let is_list = ui.widget::<contact_list::HudContactList>(node).is_some();
    let is_bar = ui.widget::<maneuvers::HudManeuvers>(node).is_some();
    if !is_target && !is_status && !is_list && !is_bar {
        return None;
    }
    let gates = EventGates {
        mouse_pick_blocked: contact_list::mouse_pick_blocked(ui),
        player_ship: ui.services.player_ship(),
        key_down: record.down,
        wheel,
        strafe_held,
    };
    let taken = ui.with_widget(node, false, |w, ui| {
        let any = w.as_any_mut();
        if let Some(t) = any.downcast_mut::<target::HudTarget>() {
            return t.on_event(ui, msg, gates);
        }
        if let Some(l) = any.downcast_mut::<contact_list::HudContactList>() {
            return l.on_event(msg, gates);
        }
        if let Some(b) = any.downcast_mut::<maneuvers::HudManeuvers>() {
            return b.on_event(ui, msg, gates);
        }
        any.downcast_mut::<status::HudStatus>()
            .is_some_and(|s| s.on_event(ui, node, msg, gates))
    });
    // The panels' commands act on the client inside their handler in the
    // reference: the client serves what the handler left as it returns
    // (decision O70; D1287, D2002).
    if is_target || is_status {
        ui.request(crate::client::ClientRequest::HudPanelCommands);
    }
    Some(taken)
}

/// `HUD_Core::OnEvent`'s command 0x6d (`USER_MINIMIZE_HUD`,
/// `hud_status_core.cpp:253`): with the status and the target panel both
/// closed both are sent it, which opens them; else each open one, which
/// closes it. Then the NeuroNet bar's panel closes.
fn toggle_panels(ui: &mut Ui, send: &mut dyn FnMut(&mut Ui, NodeId)) {
    let registered: Vec<NodeId> = ui.registered().collect();
    let status = registered.iter().copied().find_map(|id| {
        let panel = ui.widget::<status::HudStatus>(id)?;
        Some((id, panel.state.expanded))
    });
    let target = registered.iter().copied().find_map(|id| {
        let panel = ui.widget::<target::HudTarget>(id)?;
        Some((id, panel.expanded))
    });
    let both_closed = [status, target]
        .into_iter()
        .flatten()
        .all(|(_, open)| !open);
    for (panel, open) in [status, target].into_iter().flatten() {
        if open || both_closed {
            send(ui, panel);
        }
    }
    crate::neuronet::main_button::on_modal_open(ui);
}

/// What the client hands the HUD each frame about the player
/// (`GetPlayerObjRW` and the client's player state).
#[derive(Debug, Default)]
pub struct PlayerView<'a> {
    /// The route state (the player's waypoints, the best path and its base
    /// watch), `None` without the client's.
    pub nav: Option<crate::best_path::NavView<'a>>,
    /// The client's world: single player's shared one, or the one of a
    /// remote server's client.
    pub world: Option<&'a mut game_sim::object::World>,
    /// The player's ship there.
    pub ship: Option<game_sim::object::ObjHandle>,
    /// The ships of the player's group in formation, as a remote server
    /// lists them.
    pub group: &'a [u32],
    /// The player's character's name (`GetPlayerCharacterNamebaseline`).
    pub name: &'a [u16],
    /// The game session flags (`TestGameSessionFlags`).
    pub session_flags: u32,
    /// The status panel's mouse-flight latches the client keeps (the
    /// reference's process statics); `None` leaves the panel's own.
    pub status_latches: Option<status::StatusLatches>,
    /// `GetPlayerConnectionId`.
    pub connection_id: u32,
    /// The player's equipment list (`G_PlayerEquipDescList`).
    pub equipment: &'a [game_sim::protocol::records::EquipRecord],
    /// `IsMouseFlightUnlocked`, `IsMouseFlightHoldThresholdReached`.
    pub mouse_flight_unlocked: bool,
    pub mouse_flight_hold_reached: bool,
    /// The HUD camera watches a client ship, which its attach hands every
    /// element (`HudElementListSetTarget`): the elements' `Target` and the
    /// status panel's view object.
    pub camera_ship: bool,
    /// The HUD's elements render this frame (`HudElementListRender`: the
    /// HUD camera watching an object, the interface and HUD options on),
    /// which in the reference comes before the elements' draw.
    pub hud_renders: bool,
    /// The client's objects (`ClientObjDb`).
    pub objects: Option<&'a crate::objects::ClientObjects>,
    /// The visit flags (`SetPlayerVisitFlags`).
    pub visited: Option<&'a std::collections::BTreeMap<u32, u8>>,
    /// `GetClientFrameTimeCapped`, for the frame's draw.
    pub frame_time: f64,
    /// The key names bound to the status panel's cancel commands
    /// ([`status::CANCEL_COMMANDS`]; `KeyMapFindActiveBinding`,
    /// `KeyMapFormatBindingName`), each command without an active binding
    /// left out.
    pub key_bindings: Vec<(u32, Vec<u16>)>,
    /// The target view's wireframes of the player's target, which the
    /// client reads from the engine when the target changes.
    pub view_wires: Option<std::sync::Arc<target::part_cache::ViewWires>>,
}

/// What the elements read of the player before an interface update:
/// the maneuver bar's [`maneuvers::ManeuverFlight`], read only when its
/// `Update` will lay the bar out (the cursor drawn, the interface and HUD
/// options on, the ship there and no letterbox), the status panel's
/// [`status::StatusInput`] (with the client's latches, when it hands
/// them), and the target panel's player target and client state.
pub fn update_flight(ui: &mut Ui, hud: &HudElements, mut player: PlayerView<'_>) {
    update_player(ui, hud, &mut player);
    update_lists(ui, hud, player);
}

/// The part of [`update_flight`] the elements' `Update` reads, which the
/// space state's `Init` hands them too: the reference has the player's ship
/// from `SpawnPlayerShip` on (`G_PlayerShipWatcher`), before the first
/// interface update.
pub fn update_player(ui: &mut Ui, hud: &HudElements, player: &mut PlayerView<'_>) {
    let window = |name: &[u8]| {
        hud.items
            .iter()
            .find(|i| i.name() == name)
            .and_then(|i| i.window())
    };
    let ship = player.ship;
    if let Some(window) = window(maneuvers::SECTION) {
        let shown = ui.cursor_drawn
            && ui.services.game_option(maneuvers::OPT_INTERFACE_GROUP) != 0
            && ui.services.game_option(maneuvers::OPT_HUD) != 0
            && ship.is_some()
            && !ui.services.letterbox_visible();
        let flight = match player.world.as_deref_mut() {
            Some(world) if shown => {
                let blocked = contact_list::mouse_pick_blocked(ui);
                let ids = maneuvers::maneuver_ids(ui, window);
                let mut ship = crate::player_behavior::PlayerShip { world, ship };
                maneuvers::ManeuverFlight::read(&mut ship, &ids, blocked)
            }
            _ => None,
        };
        maneuvers::set_flight(ui, window, flight);
    }
    if let Some(window) = window(status::ITEM_NAME) {
        let mut ship = match (player.world.as_deref_mut(), ship) {
            (Some(world), Some(h)) => status::live::ship_from_world(world, h),
            _ => None,
        };
        // The docking hold's caption of the ship's target and the loot in
        // reach (`HudBuildObjectCaption`, `IsLootInReach`).
        let mut loot_in_reach = false;
        if let (Some(world), Some(h)) = (player.world.as_deref_mut(), player.ship) {
            if let Some(behavior) = ship.as_mut().and_then(|s| {
                let tradelane = s.tradelane;
                s.behavior
                    .as_mut()
                    .filter(|b| b.opaque_168 == 0 && !tradelane && b.docking_port_status != 0)
            }) {
                let known = known::Known {
                    visited: player.visited,
                    objects: player.objects,
                };
                behavior.target_caption = status::live::docking_target_caption(world, h, known, ui);
            }
            if let Some(objects) = player.objects {
                loot_in_reach = crate::player_tractor::loot_in_reach(world, h, objects);
            }
        }
        let count = |arch: &[u8]| {
            status::live::non_mission_count(player.equipment, neuron_core::id::create_id(arch))
        };
        let input = status::StatusInput {
            ship,
            view_object: player.camera_ship,
            target: player.camera_ship,
            session_flags: player.session_flags,
            mouse_flight_unlocked: player.mouse_flight_unlocked,
            mouse_flight_hold_reached: player.mouse_flight_hold_reached,
            mouse_pick_blocked: contact_list::mouse_pick_blocked(ui),
            repair_count: count(status::NANOBOT_ARCH),
            battery_count: count(status::SHIELD_BATTERY_ARCH),
            bindings: player.key_bindings.clone(),
            ..status::StatusInput::default()
        };
        let input = status::StatusInput {
            loot_in_reach,
            ..input
        };
        status::update_input(ui, window, input);
        if let Some(latches) = player.status_latches
            && let Some(w) = ui.widget_mut::<status::HudStatus>(window)
        {
            w.input.latches = latches;
        }
    }
    // The cruise caption's engine (the player ship's first engine).
    if let Some(window) = window(cruise_progress::NAME) {
        let input = match (player.world.as_deref(), ship) {
            (Some(world), Some(h)) => world
                .get(h)
                .and_then(|o| o.as_equipped())
                .and_then(|e| e.equipment.first(game_sim::equip::types::ENGINE))
                .and_then(|e| match &e.kind {
                    game_sim::equip::EquipKind::Engine(s) => Some(cruise_progress::CruiseInput {
                        cruise_active: s.cruise_active,
                        charge_time: s.arch.cruise_charge_time,
                        elapsed: s.cruise_charge_elapsed,
                    }),
                    _ => None,
                }),
            _ => None,
        };
        cruise_progress::set_input(ui, window, input);
    }
    // The gauge window's ship (`HUD_Core::Draw`'s reads).
    if let Some(window) = window(core::SECTION) {
        let input = match (player.world.as_deref(), ship) {
            (Some(world), Some(h)) => core::read_input(world, h),
            _ => None,
        };
        core::set_input(ui, window, input);
    }
    // The target panel's player target (`SyncPlayerTarget`).
    if let Some(window) = window(target::SECTION) {
        let known = known::Known {
            visited: player.visited,
            objects: player.objects,
        };
        let target = match (player.world.as_deref_mut(), ship) {
            (Some(world), Some(h)) => {
                // `SyncPlayerTarget`'s `CShip::VerifyTarget` first.
                world.verify_target(h);
                let system = world.get(h).and_then(|o| o.simple.system).unwrap_or(0);
                Some(target_view::read(world, h, system, known))
            }
            _ => None,
        };
        // `SyncPlayerTarget`'s and `HudTarget::Update`'s client objects.
        let target = target.map(|t| {
            t.map(|mut view| {
                sync_target_objects(&mut view, player.objects);
                view.geometry.wires = player.view_wires.clone().filter(|w| w.id == view.id);
                view
            })
        });
        // A waypoint's line in the information window (`ShowObjectInfo`):
        // the HUD waypoint's entry, a route's with its record's marker.
        let target = target.map(|t| {
            t.map(|mut view| {
                if view.info.type_bits & 0x200 != 0 {
                    view.info.waypoint = player
                        .world
                        .as_deref()
                        .and_then(|world| waypoint::entry(ui, world))
                        .map(|(user, index)| {
                            if user {
                                crate::neuronet::help::WaypointLine::User(index)
                            } else {
                                crate::neuronet::help::WaypointLine::Route(
                                    player
                                        .nav
                                        .as_ref()
                                        .and_then(|n| n.best_paths.waypoint(index))
                                        .map(|w| {
                                            crate::neuronet::news::fmt_sprintf(
                                                ui, &w.marker, 0x1000,
                                            )
                                        }),
                                )
                            }
                        });
                }
                view
            })
        });
        target::set_player_target(ui, window, target);
        // The session flags, the formation and the connection for the
        // trade button.
        let formation = player.world.as_deref().is_some_and(|world| {
            crate::player_behavior::formation_available(world, ship, player.objects, player.group)
        });
        target::set_client_state(
            ui,
            window,
            player.session_flags,
            formation,
            player.connection_id,
        );
    }
}

/// The rest of [`update_flight`]: what the contact list and the targetable
/// objects draw this frame.
fn update_lists(ui: &mut Ui, hud: &HudElements, mut player: PlayerView<'_>) {
    let mut nav = player.nav.take();
    let window = |name: &[u8]| {
        hud.items
            .iter()
            .find(|i| i.name() == name)
            .and_then(|i| i.window())
    };
    let ship = player.ship;
    // The contact list's draw: its timers and, when due, its rebuild from
    // the client's objects.
    if let (Some(window), Some(objects)) = (window(contact_list::SECTION), player.objects) {
        let paused = ui.services.skip_local_server_tick();
        let empty = std::collections::BTreeMap::new();
        let visited = player.visited.unwrap_or(&empty);
        let known = known::Known {
            visited: player.visited,
            objects: Some(objects),
        };
        let ids = match (player.world.as_deref(), ship) {
            (Some(world), Some(h)) => {
                let id = world.get(h).map_or(0, |o| o.simple.id);
                let target = world
                    .inspect(h)
                    .and_then(|i| i.ship)
                    .and_then(|s| s.target)
                    .and_then(|t| world.get(t))
                    .map(|t| t.simple.id);
                (id, target)
            }
            _ => (0, None),
        };
        let hud_waypoint = player
            .world
            .as_deref()
            .and_then(|w| waypoint::live_position(ui, w));
        let targets = match (player.world.as_deref(), nav.as_mut()) {
            (Some(world), Some(nav)) => {
                contact_list::source::waypoint_targets(world, objects, ship, nav, hud_waypoint)
            }
            _ => contact_list::rebuild::WaypointTargets {
                hud_waypoint,
                ..contact_list::rebuild::WaypointTargets::default()
            },
        };
        let route_generation = nav.as_ref().map(|n| n.best_paths.route_generation);
        let nav = nav.as_mut();
        let world = player.world.as_deref_mut();
        contact_list::prepare(
            ui,
            window,
            player.frame_time,
            player.hud_renders,
            ids,
            targets,
            route_generation,
            || match world {
                Some(world) => {
                    let contacts = contact_list::source::WorldContacts::read(
                        world,
                        objects,
                        visited,
                        ship,
                        player.group,
                        paused,
                    );
                    match nav {
                        Some(nav) => contacts
                            .with_nav(world, objects, ship, nav)
                            .with_hud_waypoint(hud_waypoint),
                        None => contacts.with_hud_waypoint(hud_waypoint),
                    }
                }
                None => contact_list::source::WorldContacts::default(),
            },
        );
        // What the draw reads of the rows' objects this frame.
        if let (Some(rows), Some(world)) = (
            contact_list::drawn_ids(ui, window),
            player.world.as_deref_mut(),
        ) {
            let system = ship
                .and_then(|h| world.get(h))
                .and_then(|o| o.simple.system)
                .unwrap_or(0);
            let looks = contact_list::source::read_looks(world, ship, &rows, known);
            let system = target_view::caption_system(world, system);
            contact_list::set_looks(ui, window, looks, system, player.name);
            contact_list::prune_labels(ui, window, |id| world.find_for_client(id).is_some());
        }
    }
    // The targetable objects' waypoints: the player's and the best path's
    // records, resolved.
    if let (Some(window), Some(nav), Some(world), Some(objects)) = (
        window(targetable_objects::SECTION),
        nav.as_mut(),
        player.world.as_deref(),
        player.objects,
    ) {
        let system = ship
            .and_then(|h| world.get(h))
            .map_or(0, |o| o.physical.system);
        let inputs = crate::best_path::nav_inputs(world, objects, system, nav);
        if let Some(t) = ui.widget_mut::<targetable_objects::HudTargetableObjects>(window) {
            t.nav = inputs;
        }
    }
    // `HudCommIsWatchedObjectId`'s speakers, which the targetable objects'
    // marks read.
    // The receiver's window is a nameless root, found by its widget as the
    // comm's update finds it: its HUD item's name is `RadioReceiver`, not
    // the section's (PT51).
    let comm_watched = receiver::find(ui)
        .and_then(|w| ui.widget::<receiver::HudReceiver>(w))
        .map_or([0; 2], |r| r.slots.watched_ids());
    if let Some(t) = window(targetable_objects::SECTION)
        .and_then(|w| ui.widget_mut::<targetable_objects::HudTargetableObjects>(w))
    {
        t.comm_watched = comm_watched;
    }
    if let Some(l) =
        window(contact_list::SECTION).and_then(|w| ui.widget_mut::<contact_list::HudContactList>(w))
    {
        l.comm_watched = comm_watched;
    }
    // The targetable objects' pick gate (`OnEvent` 6).
    if let Some(window) = window(targetable_objects::SECTION) {
        targetable_objects::set_mouse_flight(
            ui,
            window,
            player.mouse_flight_unlocked,
            player.mouse_flight_hold_reached,
        );
    }
}

/// The target and status panels' commands (`HudTarget::OnEvent`'s clear,
/// sub-target, enemy, scan, tractor and fire-forward cases,
/// `HUD_Status::OnEvent`'s ship commands), applied in the order their
/// handlers left them: the messages for the server, and the fire
/// commands' launchers into `client.fires`. The client serves them as
/// each handler returns (`ClientRequest::HudPanelCommands`, decision O70,
/// D1287, D2002); [`apply_commands`] takes what the panels' updates left.
/// The maneuver bar's `OnResult` for the answers the delivery held
/// ([`maneuver_input::apply_answers`]), run on the bar's state where the
/// reference's RPC pump runs it: inside the delivery of the frame's
/// `TickLocalServer`, so its `SetManeuver` reaches the server in that
/// tick. Nothing without the bar or answers.
pub fn apply_request_answers(
    ui: &mut Ui,
    world: &mut game_sim::object::World,
    ship: Option<game_sim::object::ObjHandle>,
    hud_request: &mut maneuver_input::HudRequestSlot,
) -> Vec<game_sim::protocol::ToServer> {
    if hud_request.answers.is_empty() {
        return Vec::new();
    }
    let Some(node) = ui.find_by_name(maneuvers::NAME) else {
        return Vec::new();
    };
    let Some(mut state) = ui
        .widget_mut::<maneuvers::HudManeuvers>(node)
        .map(|b| b.bar_state())
    else {
        return Vec::new();
    };
    let packets = maneuver_input::apply_answers(world, ship, &mut state, hud_request);
    if let Some(b) = ui.widget_mut::<maneuvers::HudManeuvers>(node) {
        b.set_bar_state(&state);
    }
    packets
        .into_iter()
        .map(game_sim::protocol::ToServer::Client)
        .collect()
}

pub fn apply_panel_commands(
    ui: &mut Ui,
    world: &mut game_sim::object::World,
    ship: Option<game_sim::object::ObjHandle>,
    client: PlayerCommandState<'_>,
) -> Vec<game_sim::protocol::ToServer> {
    use game_sim::protocol::common::SetWeaponGroup;
    use game_sim::protocol::{CommonMessage, ToServer};
    fn common(out: &mut Vec<ToServer>, message: CommonMessage) {
        out.push(ToServer::Common(message));
    }
    fn common_client(out: &mut Vec<ToServer>, message: game_sim::protocol::ClientMessage) {
        out.push(ToServer::Client(message));
    }
    let PlayerCommandState {
        groups,
        equipment,
        ship_arch,
        single_player,
        credits,
        objects,
        fires,
        voices,
        toggles: toggles_state,
        hud_request: _,
        panel_inputs,
    } = client;
    let mut out = Vec::new();
    // `GetAimPoint` of the targetable objects, where the fire commands aim.
    let aim = ui
        .find_by_name(targetable_objects::SECTION)
        .and_then(|w| ui.widget::<targetable_objects::HudTargetableObjects>(w))
        .map(|t| t.aim_point);
    let targets = |packets: Vec<game_sim::protocol::common::SetTarget>| {
        packets
            .into_iter()
            .map(|p| ToServer::Common(CommonMessage::SetTarget(p)))
    };
    // The target panel's `USER_CLEAR_TARGET` (`ClearTargetOf`: the ship's
    // own target only).
    let clear = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .is_some_and(|t| std::mem::take(&mut t.pending_clear));
    if clear
        && let Some(ship) = ship
        && let Some(p) = crate::player_target::set_target(
            world,
            ship,
            None,
            crate::player_target::SUBOBJ_ID_NONE,
        )
    {
        common(&mut out, CommonMessage::SetTarget(p));
    }
    // The status panel's ship commands, in order.
    let commands = ui
        .find_by_name(status::NAME)
        .and_then(|n| ui.widget_mut::<status::HudStatus>(n))
        .map(|s| std::mem::take(&mut s.state.pending))
        .unwrap_or_default();
    // `ShouldSkipLocalServerTick`: the ship ignores the space commands
    // (the launcher toggles, `CliShipHandleEquipUpdate`).
    let paused = ui.services.skip_local_server_tick();
    for command in commands {
        let mut toggles = weapon_groups::WeaponGroupPackets::default();
        match command {
            status::ShipCommand::Afterburner(on) => {
                crate::player_behavior::PlayerShip { world, ship }.afterburner(on);
            }
            status::ShipCommand::ToggleAutoAvoidance => {
                toggles_state.auto_avoidance = !toggles_state.auto_avoidance;
                crate::player_behavior::PlayerShip { world, ship }
                    .auto_avoidance(toggles_state.auto_avoidance);
            }
            status::ShipCommand::ToggleAutoLevel => {
                toggles_state.auto_level = !toggles_state.auto_level;
                crate::player_behavior::PlayerShip { world, ship }
                    .auto_level(toggles_state.auto_level);
            }
            // The first update with a view: group 0 stored from the active
            // launchers when it is new, else activated.
            status::ShipCommand::FirstGroup => {
                if groups.groups.iter().any(|g| g.id == 0) {
                    if !paused {
                        toggles = groups.activate(world, ship, 0);
                    }
                } else {
                    toggles.text = Some(groups.store_active(world, ship, 0));
                    groups.current = 0;
                }
            }
            // `StoreActive(group)`, which sends the groups.
            status::ShipCommand::StoreGroup(group) => {
                toggles.text = Some(groups.store_active(world, ship, group));
            }
            // A group selected: the current one stored first.
            status::ShipCommand::SelectGroup(group) => {
                let text = groups.store_active(world, ship, groups.current);
                common(
                    &mut out,
                    CommonMessage::SetWeaponGroup(SetWeaponGroup { data: text }),
                );
                groups.current = group;
                if !paused {
                    toggles = groups.activate(world, ship, group);
                }
            }
            // The nanobots and shield batteries: the first entry of the
            // archetype in the client's list that no mission gave used (`IObjAffect::use_item`)
            // unless the hull or every shield is whole, with its UI sound.
            status::ShipCommand::UseRepair | status::ShipCommand::UseBattery => {
                let repair = command == status::ShipCommand::UseRepair;
                let arch = neuron_core::id::create_id(if repair {
                    status::NANOBOT_ARCH
                } else {
                    status::SHIELD_BATTERY_ARCH
                });
                let item = crate::receiver::player_equipment::first_non_mission(equipment, arch);
                let request = match (item, ship) {
                    (Some(item), Some(ship)) => use_item(world, ship, item, repair),
                    _ => None,
                };
                let sound = match (repair, request.is_some()) {
                    (true, true) => 0x28,
                    (false, true) => 0x29,
                    (true, false) => 0x2a,
                    (false, false) => 0x2b,
                };
                if let Some(request) = request {
                    out.push(ToServer::Client(
                        game_sim::protocol::ClientMessage::RequestUseItem(request),
                    ));
                }
                ui.services.play_or_rewind_ui_sound_slot(sound);
            }
            // `ToggleLauncher`: only a launcher of the ship (`FindTargetEquip`,
            // `CELauncher::cast`): UI sound 0x17, the launcher toggled, an
            // active gun aimed at the ship's target (locally), and the
            // groups' current one stored again.
            status::ShipCommand::ToggleLauncher(equip) => {
                let launcher = ship.filter(|&h| {
                    world
                        .get(h)
                        .and_then(|o| o.as_equipped())
                        .and_then(|eq| eq.equipment.by_id(equip))
                        .is_some_and(|e| e.type_bits & game_sim::equip::types::LAUNCHER != 0)
                });
                if let Some(ship) = launcher {
                    ui.services.play_or_rewind_ui_sound_slot(0x17);
                    if !paused {
                        toggles
                            .activate
                            .extend(weapon_groups::toggle_launcher(world, ship, equip));
                    }
                    weapon_groups::aim_toggled_gun(world, ship, equip);
                    toggles.text = Some(groups.store_active(world, Some(ship), groups.current));
                }
            }
            // `TractorInAllLoot`: the loot near the ship to its tractor.
            status::ShipCommand::TractorAllLoot => {
                if let (Some(ship), Some(objects)) = (ship, objects)
                    && let Some(p) =
                        crate::player_tractor::tractor_in_all_loot(world, ship, objects)
                {
                    common(&mut out, CommonMessage::TractorObjects(p));
                }
            }
            // The fire commands, fired by the space state (D1287).
            status::ShipCommand::FireLauncher(_)
            | status::ShipCommand::FireGroup { .. }
            | status::ShipCommand::FireSeekers(_)
            | status::ShipCommand::FireDroppers(_) => {
                if let Some(ship) = ship
                    && let Some(fire) = fire::status_fire(command, world, ship, groups, aim)
                {
                    fires.push(fire);
                }
            }
        }
        out.extend(
            toggles
                .activate
                .into_iter()
                .map(|p| ToServer::Common(CommonMessage::ActivateEquip(p))),
        );
        out.extend(targets(toggles.targets));
        if let Some(text) = toggles.text {
            common(
                &mut out,
                CommonMessage::SetWeaponGroup(SetWeaponGroup { data: text }),
            );
        }
    }
    // The target panel's sub-target commands: the ship's command 0x1c
    // (`SpaceSendCommand`, `CliShipHandleEquipUpdate`): unless the local
    // server's tick is skipped, the view's object with the key as the
    // target and every gun's (`CliShipSetTarget`, `CliEquippedObjSetGunTarget`).
    let sub = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .and_then(|t| t.pending_sub_target.take());
    if let (Some((id, key)), Some(ship)) = (sub, ship)
        && !paused
        && let Some(object) = world.find_for_client(id)
    {
        let change = crate::player_target::set_target_with_guns(world, ship, Some(object), key);
        out.extend(targets(target::given(ui, change)));
        // The panel's next update reads the new sub-target, as the
        // reference's reads the ship's.
        if let Some(view) = ui
            .find_by_name(target::NAME)
            .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
            .and_then(|t| t.player_target.as_mut())
            .and_then(Option::as_mut)
        {
            target_view::refresh_sub_target(world, ship, view);
        }
    }
    // The target panel's comm button (`HudTarget::SetProperty`): the view
    // object hailed by the player's ship in its system (`IServer::Hail`).
    let hail = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .and_then(|t| t.pending_hail.take());
    if let (Some(view), Some(o)) = (hail, ship.and_then(|h| world.get(h))) {
        common_client(
            &mut out,
            game_sim::protocol::ClientMessage::Hail(game_sim::protocol::to_server::Hail {
                field_00: o.simple.id,
                field_04: view,
                field_08: o.simple.system.unwrap_or(0),
            }),
        );
    }
    // The target panel's enemy commands (`HudTarget::OnEvent` 0x24 to
    // 0x26): the picked enemy, when there is one, with the guns.
    let enemy = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .and_then(|t| t.pending_enemy.take());
    if let (Some(command), Some(ship)) = (enemy, ship) {
        let picked = match command {
            target::EnemyCommand::Next => crate::player_target::next_enemy(world, ship),
            target::EnemyCommand::Previous => crate::player_target::previous_enemy(world, ship),
            target::EnemyCommand::Closest => {
                crate::player_target::pick_next_target(world, ship, objects)
            }
        };
        if let Some(enemy) = picked {
            let change = crate::player_target::set_target_with_guns(
                world,
                ship,
                Some(enemy),
                crate::player_target::SUBOBJ_ID_NONE,
            );
            out.extend(targets(target::given(ui, change)));
        }
    }
    // The target panel's `USER_SCAN_CARGO` (`HudTarget::OpenScanner`): a
    // ship-like target (type bits 0x7f0000) scanned by the player's ship
    // (`IObjInspect::scan_cargo`, which tells the server,
    // `SPScanCargo`), and the scanner opened over its cargo with its
    // archetype.
    let scan = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .is_some_and(|t| std::mem::take(&mut t.pending_scan));
    if scan
        && let Some(ship) = ship
        && let Some(scanned) = crate::neuronet::scanner::scan_target(world, ship)
    {
        // `NnVoiceEnqueue("scanning_cargo", 0)` once the target is a
        // ship-like one, before the scan.
        voices.push((neuron_core::id::create_id(b"scanning_cargo"), false));
        {
            common_client(&mut out, scanned.message);
            if let Some((cargo, archetype)) = scanned.cargo {
                // Out of a base. `NnScanner::Create` runs
                // `NnInventory::Create`, which binds the player's ship: its
                // hardpoint and loadout rows, which the commodity filter
                // then hides (the client's inventory input, whose ship model
                // and loadout the NeuroNet panels share).
                let inventory = match panel_inputs {
                    Some(inputs) => crate::neuronet::inventory::InventoryInput {
                        market: None,
                        ..inputs.borrow().inventory.clone()
                    },
                    None => crate::neuronet::inventory::InventoryInput {
                        credits: credits.cast_signed(),
                        ship_arch_id: ship_arch,
                        single_player,
                        max_player_ammo: world.data().constants.general.max_player_ammo,
                        ..Default::default()
                    },
                };
                let input = crate::neuronet::scanner::scanner_input(
                    world.data(),
                    inventory,
                    &cargo,
                    archetype,
                );
                let _ = crate::neuronet::scanner::open(ui, &input);
            }
        }
    }
    // The target panel's `USER_TRACTOR_BEAM` (`RequestTractor` of the
    // ship's target).
    let tractor = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .is_some_and(|t| std::mem::take(&mut t.pending_tractor));
    if tractor && let Some(ship) = ship {
        let target = world
            .inspect(ship)
            .and_then(|i| i.ship)
            .and_then(|s| s.target);
        for message in crate::player_tractor::request_tractor(world, ship, target) {
            common(&mut out, message);
        }
    }
    // The target panel's group invite: the owner of the ship's target, when
    // a player flies it (`NnGroupSendWireMessage`, command 0).
    let invite = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .is_some_and(|t| std::mem::take(&mut t.pending_invite));
    if invite && let Some(ship) = ship {
        let target = world
            .inspect(ship)
            .and_then(|i| i.ship)
            .and_then(|s| s.target)
            .and_then(|t| world.get(t))
            .filter(|t| t.as_equipped().is_some() && t.simple.owner_player != 0);
        if let Some(target) = target {
            use crate::chat::group::{command, message};
            common(
                &mut out,
                message(command::INVITE, target.simple.owner_player),
            );
        }
    }
    // The target panel's `USER_FIRE_FORWARD`: every active launcher along
    // its barrels, fired by the space state before the server's tick (D1287).
    let forward = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .is_some_and(|t| std::mem::take(&mut t.pending_fire_forward));
    if forward && ship.is_some() {
        fires.push(fire::FireRequest::default());
    }
    out
}

/// The HUD's commands that reach the player's ship, applied right after
/// the frame's command dispatch (where the reference's handlers act), in
/// the order the panels took them: the target panel's clear, the status
/// panel's ship commands (the afterburner, the flight toggles, the weapon
/// groups and the launcher toggles), the target panel's sub-target and
/// enemy commands, the contact list's selected row (`SendSelectTarget`,
/// the select-target command 0x1c that the ship's `Slot1cc` turns into
/// `SetTargetWithGuns`) and a click's pick, then the maneuver bar's
/// commands, which read the target the click just set (PT38). Answers the
/// packets for the server, in order. The
/// camera's command slots (`HandleCommand70`, `HandleCommand74`), which
/// take none of these commands, are not asked (D2003).
pub fn apply_commands(
    ui: &mut Ui,
    world: &mut game_sim::object::World,
    ship: Option<game_sim::object::ObjHandle>,
    client: PlayerCommandState<'_>,
) -> Vec<game_sim::protocol::ToServer> {
    use game_sim::protocol::{CommonMessage, ToServer};
    fn common(out: &mut Vec<ToServer>, message: CommonMessage) {
        out.push(ToServer::Common(message));
    }
    let targets = |packets: Vec<game_sim::protocol::common::SetTarget>| {
        packets
            .into_iter()
            .map(|p| ToServer::Common(CommonMessage::SetTarget(p)))
    };
    // The target and status panels' commands their handlers left (those a
    // dispatch served are gone: `ClientRequest::HudPanelCommands`).
    let mut out = apply_panel_commands(
        ui,
        world,
        ship,
        PlayerCommandState {
            voices: &mut *client.voices,
            hud_request: &mut *client.hud_request,
            ..client
        },
    );
    // `ShouldSkipLocalServerTick`: the ship ignores the space commands.
    let paused = ui.services.skip_local_server_tick();
    // PT38: the contact list's row and a click's pick select the target
    // before the maneuver bar's commands act, as the reference's click
    // sends `SendSelectTarget` at once: a formation the same frame forms
    // on the row just clicked.
    // The navigation map's select tool sends the same command.
    let selection = ui
        .find_by_name(contact_list::NAME)
        .and_then(|list| contact_list::take_selection(ui, list))
        .or_else(|| crate::neuronet::navmap::take_selection(ui));
    if let (Some(id), Some(ship)) = (selection, ship)
        && !paused
        && let Some(target) = world.find_for_client(id)
    {
        let change = crate::player_target::set_target_with_guns(
            world,
            ship,
            Some(target),
            crate::player_target::SUBOBJ_ID_NONE,
        );
        out.extend(targets(target::given(ui, change)));
    }
    // A click's pick (`HudTargetableObjects::OnEvent` 6): the select-target
    // command 0x1c with the picked object and its sub-object.
    let picked = ui
        .find_by_name(targetable_objects::SECTION)
        .and_then(|w| targetable_objects::take_pending_select(ui, w));
    if let (Some((id, sub)), Some(ship)) = (picked, ship)
        && !paused
        && let Some(target) = world.find_for_client(id)
    {
        let change = crate::player_target::set_target_with_guns(world, ship, Some(target), sub);
        out.extend(targets(target::given(ui, change)));
    }
    // The maneuver bar's commands and its throttle ramp, queued by its
    // handler and applied here after the dispatch (D2005), after the
    // panels' leftovers.
    let bar = ui.find_by_name(maneuvers::NAME).and_then(|n| {
        let b = ui.widget_mut::<maneuvers::HudManeuvers>(n)?;
        Some((
            n,
            std::mem::take(&mut b.pending),
            b.throttle_rate,
            b.bar_state(),
        ))
    });
    if let Some((node, commands, rate, mut state)) = bar {
        let frame_time = ui.frame_time;
        let packets = maneuver_input::apply(
            world,
            ship,
            &mut state,
            &commands,
            rate,
            frame_time,
            client.voices,
            client.hud_request,
        );
        if let Some(b) = ui.widget_mut::<maneuvers::HudManeuvers>(node) {
            b.set_bar_state(&state);
        }
        out.extend(packets.into_iter().map(ToServer::Client));
    }
    // The target panel's update's clear of a target cloaked or beyond 10 km
    // (`HudTarget::Update`'s `ClearTargetOf`), made after the commands its
    // frame's input gave, as the reference's update follows their
    // handlers: only while that object is still the ship's target.
    let lost = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .and_then(|t| t.pending_lost_clear.take());
    if let (Some(id), Some(ship)) = (lost, ship)
        && world
            .inspect(ship)
            .and_then(|i| i.ship)
            .and_then(|s| s.target)
            .and_then(|t| world.get(t))
            .is_some_and(|o| o.simple.id == id)
        && let Some(p) = crate::player_target::set_target(
            world,
            ship,
            None,
            crate::player_target::SUBOBJ_ID_NONE,
        )
    {
        common(&mut out, CommonMessage::SetTarget(p));
    }
    // The hostile target gone, the closest enemy in its place
    // (`HudPostCommand(0x26, 0)` from the update).
    let replace = ui
        .find_by_name(target::NAME)
        .and_then(|t| ui.widget_mut::<target::HudTarget>(t))
        .is_some_and(|t| std::mem::take(&mut t.pending_replacement));
    if replace
        && let Some(ship) = ship
        && let Some(enemy) = crate::player_target::pick_next_target(world, ship, client.objects)
    {
        let change = crate::player_target::set_target_with_guns(
            world,
            ship,
            Some(enemy),
            crate::player_target::SUBOBJ_ID_NONE,
        );
        out.extend(targets(target::given(ui, change)));
        ui.services
            .play_or_rewind_ui_sound_slot(target::TARGET_CHANGE_SOUND);
    }
    out
}

/// The client objects' part of the target panel's view: `SyncPlayerTarget`
/// loses a target without a client object (`ClientObjDb_FindObject(id,
/// 0)`), and `HudTarget::Update`'s cloak and 10 km clear looks the target
/// up among the client's ships (`ClientObjDb_FindObject(id, 1)`,
/// `hud_target_panel.cpp:1199`): any other target, a solar's or a loot's,
/// is never cleared by it (PT78), and a watch-listed one
/// (`bWatchListed`, a mission's mark) at no distance.
pub(crate) fn sync_target_objects(
    view: &mut target::TargetView,
    objects: Option<&crate::objects::ClientObjects>,
) {
    view.lost = objects.is_some_and(|o| o.find(view.id, 0).is_none());
    if !objects.is_some_and(|o| o.find(view.id, 1).is_some()) {
        view.cloaked = false;
        view.far = false;
    }
    if objects.is_some_and(|o| o.watch_listed.contains(&view.id)) {
        view.far = false;
    }
}

/// What the client hands [`apply_commands`] of the player: the weapon
/// groups (`G_WeaponGroups`) and the equipment list
/// (`G_PlayerEquipDescList`).
#[derive(Debug)]
pub struct PlayerCommandState<'a> {
    pub groups: &'a mut weapon_groups::WeaponGroups,
    pub equipment: &'a [game_sim::protocol::records::EquipRecord],
    /// `GetPlayerShipArchetypeId` (the scanner's inventory).
    pub ship_arch: u32,
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// `GetPlayerCreditsbaseline`.
    pub credits: u32,
    /// The client's objects (`TractorInAllLoot`'s loot bucket).
    pub objects: Option<&'a crate::objects::ClientObjects>,
    /// The fire commands taken, for the space state to fire
    /// (`CliShipFireWeapons`, D1287).
    pub fires: &'a mut Vec<fire::FireRequest>,
    /// The NeuroNet voice lines asked for (`NnVoiceEnqueue`; the client's
    /// [`crate::client::ClientCore::nn_voice_requests`]).
    pub voices: &'a mut Vec<(u32, bool)>,
    /// The status panel's auto-level and auto-avoidance toggles.
    pub toggles: &'a mut status::StatusToggles,
    /// The player's ship's request callback while it is the maneuver
    /// bar's (the receiver's [`crate::receiver::PlayerState::hud_request`]).
    pub hud_request: &'a mut maneuver_input::HudRequestSlot,
    /// The client's NeuroNet panel inputs (`None` in tests): the cargo
    /// scanner's inventory binds the player's ship from them.
    pub panel_inputs: Option<&'a std::cell::RefCell<crate::neuronet::PanelInputs>>,
}

/// `HUD_Status::OnEvent`'s nanobot (`repair`) or battery test with
/// `FClientEquippedObj::use_item` (`IObjAffect` slot 22): the hull below
/// whole, or a shield below whole with hit points; then the item in the
/// ship's hold, its count capped by the hold's, asked of the server
/// (`SPRequestUseItem`).
pub fn use_item(
    world: &game_sim::object::World,
    ship: game_sim::object::ObjHandle,
    item: &game_sim::protocol::records::EquipRecord,
    repair: bool,
) -> Option<game_sim::protocol::to_server::RequestUseItem> {
    let o = world.get(ship)?;
    let eq = o.as_equipped()?;
    #[allow(clippy::cast_possible_truncation, clippy::float_cmp)]
    let wanted = if repair {
        // `!(get_relative_health() == 1.0)`: NaN uses them.
        (o.simple.relative_health() as f32) != 1.0
    } else {
        eq.equipment
            .traverse(game_sim::equip::types::SHIELD, false)
            .into_iter()
            .filter_map(|s| eq.equipment.get(s))
            .any(|e| (e.relative_health() as f32) < 1.0 && e.max_hit_points() > 0.0)
    };
    if !wanted {
        return None;
    }
    let cargo = eq.equipment.by_id(item.id)?;
    let game_sim::equip::EquipKind::Cargo(c) = &cargo.kind else {
        return None;
    };
    let count = c.count.min(u32::try_from(item.count).unwrap_or(0));
    Some(game_sim::protocol::to_server::RequestUseItem {
        object_id: o.simple.id,
        item_id: item.id,
        count: u16::try_from(count).unwrap_or(u16::MAX),
    })
}

/// `OracleOnHudElementsLoaded`: `layout.jsonl`'s `hud` head and a
/// `huditem` per kept element (`rtti` null, decision O53 (4)).
#[must_use]
pub fn oracle_lines(frame: u32, path: &[u8], hud: &HudElements) -> Vec<String> {
    let mut lines = Vec::new();
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "hud")
        .str_bytes("path", path)
        .int("static_blend", hud.config.static_blend)
        .uint("items", u32::try_from(hud.items.len()).unwrap_or(u32::MAX));
    lines.push(j.finish());
    for (i, item) in (0u32..).zip(&hud.items) {
        let mut j = OracleJson::new();
        j.uint("frame", frame)
            .str("rec", "huditem")
            .uint("i", i)
            .str_bytes("name", item.name())
            .null("rtti")
            .int("tooltip", item.tooltip_ids());
        lines.push(j.finish());
    }
    lines
}

/// What the panels' first updates read of the client, handed right after
/// the HUD's load: the game session flags (the target panel's; the status
/// panel's come with its input) and the status panel's mouse-flight
/// latches, which outlive a HUD in the reference.
pub fn hand_client_state(
    ui: &mut Ui,
    hud: &HudElements,
    session_flags: u32,
    latches: status::StatusLatches,
) {
    for item in &hud.items {
        let Some(window) = item.window() else {
            continue;
        };
        if let Some(t) = ui.widget_mut::<target::HudTarget>(window) {
            t.session_flags = session_flags;
        }
        if let Some(s) = ui.widget_mut::<status::HudStatus>(window) {
            s.input.session_flags = session_flags;
            s.input.latches = latches;
        }
    }
}

/// The status panel's mouse-flight latches as its last update left them,
/// for the client to keep; `None` without the panel.
#[must_use]
pub fn status_latches(ui: &mut Ui) -> Option<status::StatusLatches> {
    let window = ui.find_by_name(status::NAME)?;
    ui.widget::<status::HudStatus>(window)
        .map(|s| s.input.latches)
}

/// `HudElementListShutdown` (`hud_element_list.cpp:393`), which
/// `DestroySpaceState` runs after the camera's release: every element's
/// `Shutdown` (`HUDItem::Shutdown`, which no element overrides: nothing),
/// then every element deleted in the list's order and the list emptied.
/// An element's destructor is, for the ones with a window, the window's:
/// `~Event::Handler` (`HudDestroyEventHandler`: the input focus popped,
/// every registration of the handler erased, its cancel entries removed),
/// then `~WinControl`, which destroys and deletes every child and
/// unregisters the window. `~HUD_Receiver` (a plain `Win3D`) first deletes
/// its low-detail comm button's tree (`Win3DDeleteTree`) and channel A's
/// caption's (`~FCommChannel`), since `~Win3D` destroys its children
/// without deleting them. The static texture is
/// never loaded and the shape database never read in the port
/// (`G_HudStaticTexture`, `G_HudShapeDB.Clear`): nothing to release.
pub fn shutdown(
    ui: &mut Ui,
    hud: &mut HudElements,
    events: &std::cell::RefCell<crate::hud_events::HudEvents>,
) {
    for item in std::mem::take(&mut hud.items) {
        let Some(window) = item.window() else {
            continue;
        };
        {
            let mut events = events.borrow_mut();
            events.pop_input_focus(window);
            events.unregister_all(window);
            events.remove_cancel(window, 0);
        }
        let own = ui
            .widget::<receiver::HudReceiver>(window)
            .map(|r| [r.low_end_comm_button, r.caption]);
        for child in own.into_iter().flatten().flatten() {
            ui.delete_tree(child);
        }
        ui.delete(window);
    }
}

#[cfg(test)]
mod tests;
