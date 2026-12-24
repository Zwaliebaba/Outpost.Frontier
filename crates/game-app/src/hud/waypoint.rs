//! `HUD_Waypoint` (`hud_waypoint.cpp`, the `[Waypoint]` section of
//! `hud.ini`): the waypoint the player flies to, a client-side solar the
//! element spawns, targets, spins and scales. Its window has no children
//! and draws nothing; `Update` shows it only while the cursor is drawn,
//! the HUD options are on and there is a player ship.
//!
//! The constructor (whose reader is not read), `Create`, `Update`,
//! `UpdateInactive`, and the waypoint itself over a [`WaypointHost`]:
//! `SetWaypoint` (the client-owned "waypoint" solar in the session's world,
//! decision O66), `Render` (the target kept, the reached test, the scale
//! and the spin), `IsWaypointAt`, `HudWaypointSelectBestPath` and
//! `HudWaypointSelectPlayerWaypoint`.

use neuron_client::engine::options::INTERFACE;
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};

use super::HudItem;
use crate::best_path::PlayerWaypoint;

/// The factory's section and `HUDItem::Name`.
pub const SECTION: &[u8] = b"Waypoint";
/// The window's name and class name.
pub const NAME: &[u8] = b"HUD_Waypoint";
/// `kGameOptHud`.
pub const OPT_HUD: u32 = 0x0a;

/// The window (`HUD_Waypoint`'s `WinControl` face) and the waypoint's
/// state.
#[derive(Debug, Default)]
pub struct HudWaypoint {
    pub control: WinControl,
    /// `+0x36c`: -1; "waypoint_target%d" uses it, then counts up.
    pub spawn_counter: i32,
    /// `+0x370`: degrees.
    pub spin_angle: f32,
    /// `+0x374`: a player waypoint (else a best-path point).
    pub user: bool,
    /// `+0x378`: the entry's index (not written by the constructor; 0).
    pub index: i32,
    /// `+0x37c`: 1.0.
    pub scale: f32,
    /// `+0x380`: the "objective_reached" latch.
    pub reached: bool,
    /// `+0x384`: -1, the player waypoint's `AutoId`.
    pub id: i32,
    /// `+0x388`.
    pub field_388: i32,
    /// `+0x38c`: the waypoint is targeted.
    pub active: bool,
    /// `+0x364`: the watched waypoint solar's object id.
    pub object: Option<u32>,
}

/// `kScaleZeroDistance`, `kScaleFullDistance`, `kScalePerMeter`,
/// `kReachedDistance`, `kBestPathMatchSq`, `kUserPickDistance`,
/// `kSpinDegPerSecond`, `kDegToRad`, `kSameSpotAxis`.
const SCALE_ZERO_DISTANCE: f32 = 15.0;
const SCALE_FULL_DISTANCE: f32 = 100.0;
const SCALE_PER_METER: f32 = 0.01;
const REACHED_DISTANCE: f32 = 150.0;
const BEST_PATH_MATCH_SQ: f32 = 16.0;
const USER_PICK_DISTANCE: f32 = 300.0;
const SPIN_DEG_PER_SECOND: f32 = 250.0;
const DEG_TO_RAD: f32 = 0.017_453_292;
const SAME_SPOT_AXIS: f64 = 2.0;

/// What the waypoint reads of the client and changes in it.
pub trait WaypointHost {
    /// The player's ship (`GetPlayerObjRW`): its position and its target's
    /// object id (`get_target`).
    fn player(&self) -> Option<(Vector, Option<u32>)>;
    /// The object's position while it is there (the watcher's `get_position`).
    fn position(&self, id: u32) -> Option<Vector>;
    /// The client solar on the "waypoint" archetype at `pos` with the
    /// nickname `"waypoint_target<suffix>"`, its own vibe (affiliation -1,
    /// name ids 0x442) and no collisions, registered as a client solar:
    /// its object id.
    fn spawn(&mut self, pos: Vector, suffix: i32) -> Option<u32>;
    /// `ReleaseWaypointObject`'s `Slot15c(true)`: the solar let go.
    fn release(&mut self, id: u32);
    /// `SendTargetCommand`: the select-target command 0x1c on the object.
    fn target(&mut self, id: u32);
    /// The player's `set_target(nullptr, SUBOBJ_ID_NONE, connection)`.
    fn clear_target(&mut self);
    /// The solar's orientation (`CObject` +0x08).
    fn set_orientation(&mut self, id: u32, orientation: Matrix);
    /// `NnVoiceEnqueue("objective_reached", 0)`.
    fn objective_reached(&mut self);
    /// The player's system (`GetPlayerStarSystemIdbaseline`).
    fn system(&self) -> u32;
    /// `GetPlayerWaypointCountbaseline`.
    fn waypoint_count(&self) -> usize;
    /// `GetPlayerWaypointbaseline(index)`.
    fn waypoint(&self, index: i32) -> Option<PlayerWaypoint>;
    /// `RemovePlayerWaypointbaseline(index)`.
    fn remove_waypoint(&mut self, index: i32);
    /// `BestPathGetWaypointCount`.
    fn best_path_count(&self) -> usize;
    /// `BestPathWaypointResolvePosition(BestPathGetWaypoint(index))`.
    fn best_path_position(&mut self, index: i32) -> Option<(Vector, u32)>;
    /// `BestPathWaypointResolveObject(BestPathGetWaypoint(index))`.
    fn best_path_object(&mut self, index: i32) -> Option<u32>;
}

/// `Distance(a, b)`: z first.
fn distance(a: Vector, b: Vector) -> f64 {
    let dx = f64::from(a.x) - f64::from(b.x);
    let dy = f64::from(a.y) - f64::from(b.y);
    let dz = f64::from(a.z) - f64::from(b.z);
    (dz * dz + dy * dy + dx * dx).sqrt()
}

/// `DistanceXFirst(a, b)`.
fn distance_x_first(a: Vector, b: Vector) -> f64 {
    let dx = f64::from(a.x) - f64::from(b.x);
    let dy = f64::from(a.y) - f64::from(b.y);
    let dz = f64::from(a.z) - f64::from(b.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// The same-spot test of `SetWaypoint` and `IsWaypointAt`: x unrounded, y
/// and z as floats, each below 2.
fn same_spot(a: Vector, b: Vector) -> bool {
    let dx = f64::from(a.x) - f64::from(b.x);
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    dx.abs() < SAME_SPOT_AXIS
        && f64::from(dy).abs() < SAME_SPOT_AXIS
        && f64::from(dz).abs() < SAME_SPOT_AXIS
}

fn index_i32(i: usize) -> i32 {
    i32::try_from(i).unwrap_or(i32::MAX)
}

impl HudWaypoint {
    /// The watched solar while it is there.
    fn live(&self, host: &dyn WaypointHost) -> Option<u32> {
        self.object.filter(|&id| host.position(id).is_some())
    }

    /// `ReleaseWaypointObject`.
    fn release(&mut self, host: &mut dyn WaypointHost) {
        if let Some(id) = self.live(host) {
            host.release(id);
        }
        self.object = None;
    }

    /// `HUD_Waypoint::SetWaypoint`: the same entry on the same spot is only
    /// targeted again; otherwise the old solar is let go, a new one made at
    /// `pos`, targeted and watched, live and not reached (reached at once
    /// within 100 m of the player).
    pub fn set_waypoint(
        &mut self,
        host: &mut dyn WaypointHost,
        pos: Vector,
        user: bool,
        index: i32,
        id: i32,
    ) {
        if let Some(current) = self.live(host)
            && user == self.user
            && index == self.index
            && id == self.id
            && host.position(current).is_some_and(|p| same_spot(p, pos))
        {
            self.active = true;
            host.target(current);
            return;
        }
        self.release(host);
        self.user = user;
        self.index = index;
        self.id = id;
        let suffix = self.spawn_counter;
        self.spawn_counter = suffix.wrapping_add(1);
        let Some(solar) = host.spawn(pos, suffix) else {
            return;
        };
        host.target(solar);
        self.object = Some(solar);
        self.active = true;
        self.reached = false;
        if let (Some((player, _)), Some(at)) = (host.player(), host.position(solar))
            && distance_x_first(player, at) <= f64::from(SCALE_FULL_DISTANCE)
        {
            self.reached = true;
        }
    }

    /// `HudWaypointOnPlayerWaypointsCleared`: with a player and a live,
    /// targeted waypoint, the player's target cleared.
    pub fn on_player_waypoints_cleared(&self, host: &mut dyn WaypointHost) {
        if host.player().is_some() && self.active && self.live(host).is_some() {
            host.clear_target();
        }
    }

    /// `IsWaypointAt`: a live, targeted waypoint on the spot.
    #[must_use]
    pub fn is_waypoint_at(&self, host: &dyn WaypointHost, pos: Vector) -> bool {
        if !self.active {
            return false;
        }
        self.live(host)
            .and_then(|id| host.position(id))
            .is_some_and(|p| same_spot(p, pos))
    }

    /// `HudWaypointSelectBestPath(index)`: a record on an object targets it,
    /// else its resolved position becomes the waypoint.
    pub fn select_best_path(&mut self, host: &mut dyn WaypointHost, index: i32) {
        if usize::try_from(index).map_or(true, |i| i >= host.best_path_count()) {
            return;
        }
        if let Some(object) = host.best_path_object(index) {
            host.target(object);
            return;
        }
        if let Some((pos, _)) = host.best_path_position(index) {
            self.set_waypoint(host, pos, false, index, index);
        }
    }

    /// `HudWaypointSelectPlayerWaypoint(index)`: a waypoint on an object
    /// targets it, else its position becomes the waypoint.
    pub fn select_player_waypoint(&mut self, host: &mut dyn WaypointHost, index: i32) {
        let Some(record) = host.waypoint(index) else {
            return;
        };
        if record.object_id != 0 {
            host.target(record.object_id);
            return;
        }
        self.set_waypoint(host, record.pos, true, index, record.auto_id);
    }

    /// Whether the live waypoint's entry is still there: a player
    /// waypoint's id in the list, or a best-path record in the player's
    /// system within 4 m (squared 16) of the solar.
    fn entry_found(&self, host: &mut dyn WaypointHost, solar: u32) -> bool {
        if self.user {
            return (0..host.waypoint_count()).any(|i| {
                host.waypoint(index_i32(i))
                    .is_some_and(|r| r.auto_id == self.id)
            });
        }
        let at = host.position(solar).unwrap_or(Vector::ZERO);
        for i in 0..host.best_path_count() {
            let Some((p, system)) = host.best_path_position(index_i32(i)) else {
                continue;
            };
            if host.system() != system {
                continue;
            }
            let dx = p.x - at.x;
            let dy = p.y - at.y;
            let dz = p.z - at.z;
            let sq = f64::from(dy) * f64::from(dy)
                + f64::from(dz) * f64::from(dz)
                + f64::from(dx) * f64::from(dx);
            if sq < f64::from(BEST_PATH_MATCH_SQ) {
                return true;
            }
        }
        false
    }

    /// `HUD_Waypoint::Render`: with a player, the scale reset to 1; a live,
    /// targeted waypoint stays while the player still targets it and its
    /// entry is still there (a lost best-path one moves on to the route's
    /// first point), scales by the player's distance and is reached within
    /// 150 m (the voice; for a player waypoint, the entry at its index
    /// removed index + 1 times, which takes it and those after it, and the
    /// entry then at the index set); without one, the first player waypoint within
    /// 300 m is reached and removed with those before it. Then the solar
    /// spins about Y.
    pub fn render(&mut self, host: &mut dyn WaypointHost, dt: f32) {
        let Some((player_pos, target)) = host.player() else {
            return;
        };
        self.scale = 1.0;
        if let Some(solar) = self.live(host)
            && self.active
        {
            if target != Some(solar) {
                self.active = false;
            } else {
                if !self.entry_found(host, solar) {
                    self.release(host);
                    if !self.user {
                        self.select_best_path(host, 0);
                    }
                    return;
                }
                let d = distance(player_pos, host.position(solar).unwrap_or(Vector::ZERO));
                if d < f64::from(SCALE_ZERO_DISTANCE) {
                    self.scale = 0.0;
                } else if d < f64::from(SCALE_FULL_DISTANCE) {
                    #[allow(clippy::cast_possible_truncation)]
                    {
                        self.scale = (f64::from(SCALE_PER_METER) * d) as f32;
                    }
                }
                if !self.reached && d < f64::from(REACHED_DISTANCE) {
                    self.reached = true;
                    host.objective_reached();
                    if self.user {
                        if self.index >= 0 {
                            for _ in 0..=self.index {
                                host.remove_waypoint(self.index);
                            }
                        }
                        self.release(host);
                        if let Some(next) = host.waypoint(self.index) {
                            self.set_waypoint(host, next.pos, true, self.index, next.auto_id);
                        }
                    }
                }
            }
        } else {
            for i in 0..host.waypoint_count() {
                let i = index_i32(i);
                let Some(r) = host.waypoint(i) else {
                    continue;
                };
                if distance(player_pos, r.pos) < f64::from(USER_PICK_DISTANCE) {
                    host.objective_reached();
                    for k in (0..=i).rev() {
                        host.remove_waypoint(k);
                    }
                    break;
                }
            }
        }
        let Some(solar) = self.live(host) else {
            return;
        };
        // The sum stays unrounded for the cosine; the sine reads the
        // angle stored as a float.
        let sum = f64::from(dt) * f64::from(SPIN_DEG_PER_SECOND) + f64::from(self.spin_angle);
        #[allow(clippy::cast_possible_truncation)]
        let (c, s) = {
            self.spin_angle = sum as f32;
            let radians = sum * f64::from(DEG_TO_RAD);
            let radians_f = radians as f32;
            (radians.cos() as f32, f64::from(radians_f).sin() as f32)
        };
        let mut rotation = Matrix {
            m: [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
        };
        super::steer::rotate_rows_12(&mut rotation, 0.0);
        super::steer::rotate_rows_01(&mut rotation, 0.0);
        host.set_orientation(solar, rotation);
    }
}

/// The "waypoint" solar archetype (`CreateID("waypoint")`).
fn waypoint_archetype() -> u32 {
    neuron_core::id::create_id(b"waypoint")
}

/// `begin_mad_lib(0x442)`: the waypoint's name.
pub(super) const NAME_IDS: u32 = 0x442;

/// The route state the waypoint reads and changes: the player's waypoints,
/// the best path and its base resolver.
#[derive(Debug)]
pub struct WaypointRoute<'a> {
    pub waypoints: &'a mut crate::best_path::PlayerWaypoints,
    pub best_paths: &'a crate::best_path::BestPaths,
    pub resolver: &'a mut crate::best_path::BaseResolver,
}

/// The client's [`WaypointHost`] (decision O66): the waypoint solar lives
/// in the session's world (the shared one in single player) as a client
/// object, which the server is never told of; the target commands go to
/// the player's ship as the select-target command does
/// (`SetTargetWithGuns`), their packets kept for the server.
pub struct WorldWaypointHost<'a> {
    pub world: &'a mut game_sim::object::World,
    pub objects: &'a mut crate::objects::ClientObjects,
    pub ship: Option<game_sim::object::ObjHandle>,
    /// `GetPlayerStarSystemIdbaseline`.
    pub system: u32,
    pub route: WaypointRoute<'a>,
    /// The local server's tick is skipped: the ship takes no command.
    pub paused: bool,
    /// The packets the target commands made, in order.
    pub packets: Vec<game_sim::protocol::ToServer>,
    /// The "objective_reached" voices queued (the NN voice queue is
    /// D1115's).
    pub voices: u32,
}

impl WorldWaypointHost<'_> {
    fn live_handle(&self, id: u32) -> Option<game_sim::object::ObjHandle> {
        let h = self.world.find(id)?;
        self.world.get(h).filter(|o| !o.dead).map(|_| h)
    }
}

impl WaypointHost for WorldWaypointHost<'_> {
    fn player(&self) -> Option<(Vector, Option<u32>)> {
        let ship = self.ship?;
        let position = self.world.get(ship)?.engine.position;
        let target = self
            .world
            .inspect(ship)
            .and_then(|i| i.ship)
            .and_then(|s| s.target)
            .and_then(|h| self.world.get(h))
            .map(|o| o.simple.id);
        Some((position, target))
    }

    fn position(&self, id: u32) -> Option<Vector> {
        let h = self.live_handle(id)?;
        Some(self.world.get(h)?.engine.position)
    }

    fn spawn(&mut self, pos: Vector, suffix: i32) -> Option<u32> {
        use game_sim::protocol::fmtstr::FmtStr;
        let nickname = format!("waypoint_target{suffix}");
        let id = neuron_core::id::create_id(nickname.as_bytes());
        #[allow(clippy::cast_possible_wrap)]
        let vibe = id as i32;
        {
            let (vibes, reputation) = self.world.vibes();
            vibes.alloc(vibe);
            vibes.set_affiliation(vibe, u32::MAX, false, reputation);
            vibes.set_name(vibe, &FmtStr::new(NAME_IDS), &FmtStr::default(), None);
            vibes.set_infocard(vibe, 0);
        }
        let spawn = game_sim::object::world::SolarSpawn {
            archetype: waypoint_archetype(),
            nickname: id,
            name: nickname.into_bytes(),
            position: pos,
            vibe,
            dynamic: false,
            ..game_sim::object::world::SolarSpawn::default()
        };
        let h = self.world.spawn_solar(self.system, &spawn).ok()?;
        let key_object = crate::objects::ClientObject {
            id,
            kind: crate::objects::ClientObjectKind::Solar,
            archetype: spawn.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        self.objects.register(key_object, &*self.world);
        self.world.set_collisions(h, false);
        Some(id)
    }

    fn release(&mut self, id: u32) {
        let Some(h) = self.live_handle(id) else {
            return;
        };
        self.world.retire_client_object(h);
        if let Some((key, _)) = self.objects.find(id, 0) {
            self.objects.unregister(key);
        }
    }

    fn target(&mut self, id: u32) {
        let (Some(ship), Some(target)) = (self.ship, self.live_handle(id)) else {
            return;
        };
        if self.paused {
            return;
        }
        let packets = crate::player_target::set_target_with_guns(
            self.world,
            ship,
            Some(target),
            crate::player_target::SUBOBJ_ID_NONE,
        )
        .packets;
        self.packets.extend(packets.into_iter().map(|p| {
            game_sim::protocol::ToServer::Common(game_sim::protocol::CommonMessage::SetTarget(p))
        }));
    }

    fn clear_target(&mut self) {
        let Some(ship) = self.ship else {
            return;
        };
        if let Some(p) = crate::player_target::set_target(
            self.world,
            ship,
            None,
            crate::player_target::SUBOBJ_ID_NONE,
        ) {
            self.packets.push(game_sim::protocol::ToServer::Common(
                game_sim::protocol::CommonMessage::SetTarget(p),
            ));
        }
    }

    fn set_orientation(&mut self, id: u32, orientation: Matrix) {
        if let Some(h) = self.live_handle(id)
            && let Some(o) = self.world.get_mut(h)
        {
            o.engine.orientation = orientation;
        }
    }

    fn objective_reached(&mut self) {
        self.voices += 1;
    }

    fn system(&self) -> u32 {
        self.system
    }

    fn waypoint_count(&self) -> usize {
        self.route.waypoints.count()
    }

    fn waypoint(&self, index: i32) -> Option<PlayerWaypoint> {
        self.route.waypoints.get(index).copied()
    }

    fn remove_waypoint(&mut self, index: i32) {
        self.route.waypoints.remove(index);
    }

    fn best_path_count(&self) -> usize {
        self.route.best_paths.waypoint_count()
    }

    fn best_path_position(&mut self, index: i32) -> Option<(Vector, u32)> {
        let w = self.route.best_paths.waypoint(index)?;
        let places = crate::best_path::WorldPlaces {
            world: self.world,
            objects: self.objects,
            system: self.system,
        };
        crate::best_path::resolve_position(w, self.route.resolver, &places)
    }

    fn best_path_object(&mut self, index: i32) -> Option<u32> {
        let w = self.route.best_paths.waypoint(index)?;
        let places = crate::best_path::WorldPlaces {
            world: self.world,
            objects: self.objects,
            system: self.system,
        };
        crate::best_path::resolve_object(w, self.route.resolver, &places)
    }
}

/// The contact list's waypoint row clicks (`HudWaypointSelectPlayerWaypoint`,
/// `HudWaypointSelectBestPath`), in order, on the waypoint element.
fn select_rows(ui: &mut Ui, window: NodeId, host: &mut dyn WaypointHost) {
    let selects = ui
        .find_by_name(super::contact_list::NAME)
        .map(|w| super::contact_list::take_waypoint_selections(ui, w))
        .unwrap_or_default();
    let map = crate::neuronet::navmap::take_waypoint_selections(ui);
    let Some(w) = ui.widget_mut::<HudWaypoint>(window) else {
        return;
    };
    for (kind, index) in selects {
        if kind == 4 {
            w.select_player_waypoint(host, index);
        } else {
            w.select_best_path(host, index);
        }
    }
    // The navigation map's select tool on a route's first marker.
    for (player, index) in map {
        if player {
            w.select_player_waypoint(host, index);
        } else {
            w.select_best_path(host, index);
        }
    }
}

/// The contact list's waypoint row clicks applied with the frame's
/// commands, before the maneuver bar's (`hud::apply_commands`): the
/// reference's `SelectEntry` calls `HudWaypointSelectBestPath` and
/// `HudWaypointSelectPlayerWaypoint` inside the click, and their
/// `SendTargetCommand` targets the waypoint's object at once, so a goto
/// the same frame flies to it (o1b's Mission Waypoint goto, PT65).
pub fn apply_row_selections(ui: &mut Ui, host: &mut dyn WaypointHost) {
    let window = ui
        .registered()
        .find(|&id| ui.widget::<HudWaypoint>(id).is_some());
    if let Some(window) = window {
        select_rows(ui, window, host);
    }
}

/// The waypoint's part of the HUD's render: the reset's hook
/// (`HudWaypointOnPlayerWaypointsCleared`) when the list was emptied, the
/// contact list's waypoint row clicks the frame's commands left, then
/// `HUD_Waypoint::Render`.
pub fn render(ui: &mut Ui, window: NodeId, host: &mut dyn WaypointHost, dt: f32, cleared: bool) {
    if cleared && let Some(w) = ui.widget_mut::<HudWaypoint>(window) {
        w.on_player_waypoints_cleared(host);
    }
    select_rows(ui, window, host);
    let Some(w) = ui.widget_mut::<HudWaypoint>(window) else {
        return;
    };
    w.render(host, dt);
}

/// `HUD_Waypoint::GetWaypointEntry`: the live waypoint's entry, whether
/// it is the player's own and its index; `None` when it is not active or
/// its solar is gone.
#[must_use]
pub fn entry(ui: &Ui, world: &game_sim::object::World) -> Option<(bool, i32)> {
    let w = ui
        .registered()
        .find_map(|id| ui.widget::<HudWaypoint>(id))?;
    if !w.active {
        return None;
    }
    world.find(w.object?)?;
    Some((w.user, w.index))
}

/// What the space scene draws the waypoint's marker from
/// ([`crate::space_scene::WaypointMark`]), as `HudWaypointGetObject`,
/// `IsActive` and `GetScale` answer now; `None` without a waypoint solar.
#[must_use]
pub fn mark(
    ui: &Ui,
    world: &game_sim::object::World,
    outline: bool,
) -> Option<crate::space_scene::WaypointMark> {
    let w = ui
        .registered()
        .find_map(|id| ui.widget::<HudWaypoint>(id))?;
    let object = w.object?;
    let solar = world.get(world.find(object)?).filter(|o| !o.dead)?;
    Some(crate::space_scene::WaypointMark {
        object,
        orientation: solar.engine.orientation,
        active: w.active,
        fade: w.scale,
        cursor_drawn: ui.cursor_drawn,
        outline,
    })
}

/// The live, targeted waypoint's position (what `IsWaypointAt` compares).
#[must_use]
pub fn live_position(ui: &Ui, world: &game_sim::object::World) -> Option<Vector> {
    let w = ui
        .registered()
        .find_map(|id| ui.widget::<HudWaypoint>(id))?;
    if !w.active {
        return None;
    }
    let h = world.find(w.object?)?;
    world.get(h).filter(|o| !o.dead).map(|o| o.engine.position)
}

/// `GetClientMouseCursorDrawFlag() != 0 && GetPlayerObjRW() != nullptr`
/// (the ship through [`UiServices::player_ship`]).
///
/// [`UiServices::player_ship`]: neuron_client::ui::services::UiServices::player_ship
pub(crate) fn cursor_and_player(ui: &mut Ui) -> bool {
    ui.cursor_drawn && ui.services.player_ship()
}

impl Widget for HudWaypoint {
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
    /// `HUD_Waypoint::Create` (shared with `HUD_DamageIndicator`): the
    /// offset (0, 0, -1), the position again, then `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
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
    /// `HUD_Waypoint::Update`: shown, and the child walk, only with the
    /// cursor drawn, the interface and HUD options on and a player ship;
    /// hidden otherwise.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if ui.cursor_drawn
            && ui.services.game_option(INTERFACE) != 0
            && ui.services.game_option(OPT_HUD) != 0
            && ui.services.player_ship()
        {
            base::set_hidden_with_children(ui, id, false);
            ui.base_update(id);
            return;
        }
        base::set_hidden_with_children(ui, id, true);
    }
    /// `HUD_Waypoint::UpdateInactive` (shared with `HUD_CruiseProgress`):
    /// shown with the cursor drawn and a player ship, then the inactive
    /// child walk.
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        if cursor_and_player(ui) {
            base::set_hidden_with_children(ui, id, false);
        }
        ui.base_update_inactive(id);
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
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        base::property(ui, id, self, property)
    }
}

/// The element (`HUD_Waypoint`'s `HUDItem` face).
#[derive(Debug)]
pub struct HudWaypointItem {
    pub window: NodeId,
}

impl HudItem for HudWaypointItem {
    fn name(&self) -> &[u8] {
        SECTION
    }
    fn type_name(&self) -> &'static str {
        "class HUD_Waypoint"
    }
    fn window(&self) -> Option<NodeId> {
        Some(self.window)
    }
}

/// `HUDFACTORY<HUD_Waypoint>::Create`: the constructor, which runs
/// `Create`'s body (`Create(0, 0)`), names the window "HUD_Waypoint" and
/// sets the counters.
pub fn create(_reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let id = ui.alloc(Some(Box::new(HudWaypoint::default())));
    ui.with_widget(id, false, |w, ui| {
        w.create(ui, id, None, &mut Payload::None)
    });
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(NAME));
        n.class_name = Some("HUD_Waypoint");
    }
    if let Some(w) = ui.widget_mut::<HudWaypoint>(id) {
        w.spawn_counter = -1;
        w.spin_angle = 0.0;
        w.user = false;
        w.scale = 1.0;
        w.reached = false;
        w.id = -1;
        w.field_388 = 0;
        w.active = false;
    }
    Some(Box::new(HudWaypointItem { window: id }))
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::services::UiServices;
    use neuron_client::ui::widescreen::Surface;

    use super::*;

    struct Player(bool);
    impl UiServices for Player {
        fn player_ship(&mut self) -> bool {
            self.0
        }
        fn game_option(&mut self, _index: u32) -> i32 {
            1
        }
    }

    fn make(player: bool) -> (Ui, NodeId) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(Player(player));
        let mut reader = IniReader::new();
        let item = create(&mut reader, &mut ui).expect("an element");
        assert_eq!(item.name(), b"Waypoint");
        (ui, item.window().unwrap())
    }

    #[test]
    fn the_constructor_makes_the_window_active_and_visible() {
        let (ui, id) = make(false);
        let node = ui.node(id).unwrap();
        assert_eq!(node.name(), NAME);
        assert_eq!(node.class_name, Some("HUD_Waypoint"));
        assert_eq!(node.flags, 0x0b);
        let w = ui.widget::<HudWaypoint>(id).unwrap();
        assert_eq!(w.control.offset, Vector::new(0.0, 0.0, -1.0));
        assert_eq!((w.spawn_counter, w.id, w.scale), (-1, -1, 1.0));
    }

    #[test]
    fn update_hides_the_window_without_a_player_ship() {
        let (mut ui, id) = make(false);
        ui.update_all(0.0);
        assert_eq!(ui.node(id).unwrap().flags, 0x08);
        // Inactive now: `UpdateInactive` shows it again only with a ship.
        ui.update_all(0.0);
        assert_eq!(ui.node(id).unwrap().flags, 0x08);
    }

    #[test]
    fn update_keeps_the_window_with_a_player_ship() {
        let (mut ui, id) = make(true);
        ui.update_all(0.0);
        assert_eq!(ui.node(id).unwrap().flags, 0x0b);
    }

    /// A best-path record: its resolved position and system, and object.
    type BestRecord = (Option<(Vector, u32)>, Option<u32>);

    /// A scripted client: objects by id with positions, the player at
    /// `player` targeting `target`, the route lists, and a log.
    #[derive(Default)]
    struct Mock {
        player: Option<Vector>,
        target: Option<u32>,
        objects: std::collections::BTreeMap<u32, Vector>,
        next_id: u32,
        waypoints: Vec<PlayerWaypoint>,
        best: Vec<BestRecord>,
        system: u32,
        log: Vec<String>,
        voices: u32,
        orientation: Option<Matrix>,
    }

    impl WaypointHost for Mock {
        fn player(&self) -> Option<(Vector, Option<u32>)> {
            self.player.map(|p| (p, self.target))
        }
        fn position(&self, id: u32) -> Option<Vector> {
            self.objects.get(&id).copied()
        }
        fn spawn(&mut self, pos: Vector, suffix: i32) -> Option<u32> {
            self.next_id += 1;
            let id = 100 + self.next_id;
            self.objects.insert(id, pos);
            self.log
                .push(format!("spawn waypoint_target{suffix} as {id}"));
            Some(id)
        }
        fn release(&mut self, id: u32) {
            self.objects.remove(&id);
            self.log.push(format!("release {id}"));
        }
        fn target(&mut self, id: u32) {
            self.target = Some(id);
            self.log.push(format!("target {id}"));
        }
        fn clear_target(&mut self) {
            self.target = None;
            self.log.push("clear".into());
        }
        fn set_orientation(&mut self, _id: u32, orientation: Matrix) {
            self.orientation = Some(orientation);
        }
        fn objective_reached(&mut self) {
            self.voices += 1;
        }
        fn system(&self) -> u32 {
            self.system
        }
        fn waypoint_count(&self) -> usize {
            self.waypoints.len()
        }
        fn waypoint(&self, index: i32) -> Option<PlayerWaypoint> {
            usize::try_from(index)
                .ok()
                .and_then(|i| self.waypoints.get(i))
                .copied()
        }
        fn remove_waypoint(&mut self, index: i32) {
            if let Ok(i) = usize::try_from(index)
                && i < self.waypoints.len()
            {
                self.waypoints.remove(i);
            }
        }
        fn best_path_count(&self) -> usize {
            self.best.len()
        }
        fn best_path_position(&mut self, index: i32) -> Option<(Vector, u32)> {
            self.best.get(usize::try_from(index).ok()?)?.0
        }
        fn best_path_object(&mut self, index: i32) -> Option<u32> {
            self.best.get(usize::try_from(index).ok()?)?.1
        }
    }

    fn waypoint(x: f32, auto_id: i32) -> PlayerWaypoint {
        PlayerWaypoint {
            pos: Vector::new(x, 0.0, 0.0),
            system_id: 1,
            object_id: 0,
            auto_id,
        }
    }

    fn fresh() -> HudWaypoint {
        HudWaypoint {
            spawn_counter: -1,
            scale: 1.0,
            id: -1,
            ..HudWaypoint::default()
        }
    }

    #[test]
    fn a_best_path_row_targets_its_object_with_the_frames_commands() {
        // o1b (PT65): the contact list's Mission Waypoint row clicked, then
        // the goto in the same frame. The row's object is targeted when
        // the frame's commands are applied, not at the render after them.
        let (mut ui, _window) = make(true);
        let list = ui.alloc(Some(Box::new(
            super::super::contact_list::HudContactList::default(),
        )));
        ui.node_mut(list)
            .unwrap()
            .set_name(Some(super::super::contact_list::NAME));
        ui.register(list);
        ui.widget_mut::<super::super::contact_list::HudContactList>(list)
            .unwrap()
            .pending_waypoints = vec![(3, 0)];
        let mut host = Mock {
            player: Some(Vector::ZERO),
            best: vec![(Some((Vector::new(500.0, 0.0, 0.0), 1)), Some(55))],
            system: 1,
            ..Mock::default()
        };
        apply_row_selections(&mut ui, &mut host);
        assert_eq!(host.log, ["target 55"]);
        assert_eq!(host.target, Some(55));
        // The render after finds the row taken.
        host.log.clear();
        let window = ui
            .registered()
            .find(|&id| ui.widget::<HudWaypoint>(id).is_some())
            .unwrap();
        render(&mut ui, window, &mut host, 0.0, false);
        assert!(
            !host.log.iter().any(|l| l.starts_with("target")),
            "{:?}",
            host.log
        );
    }

    #[test]
    fn a_player_waypoint_spawns_a_targeted_solar_and_the_same_spot_only_retargets() {
        let mut host = Mock {
            player: Some(Vector::ZERO),
            waypoints: vec![waypoint(1000.0, 1), waypoint(2000.0, 2)],
            ..Mock::default()
        };
        let mut w = fresh();
        w.select_player_waypoint(&mut host, 0);
        assert_eq!(host.log, ["spawn waypoint_target-1 as 101", "target 101"]);
        assert!(w.active && w.user && !w.reached);
        assert_eq!((w.index, w.id, w.spawn_counter), (0, 1, 0));
        host.log.clear();
        w.set_waypoint(&mut host, Vector::new(1001.5, 1.0, -1.0), true, 0, 1);
        assert_eq!(
            host.log,
            ["target 101"],
            "within 2 on each axis: retargeted"
        );
        host.log.clear();
        w.set_waypoint(&mut host, Vector::new(1002.0, 0.0, 0.0), true, 0, 1);
        assert_eq!(
            host.log,
            ["release 101", "spawn waypoint_target0 as 102", "target 102"]
        );
    }

    #[test]
    fn a_waypoint_set_within_100_m_counts_as_reached_at_once() {
        let mut host = Mock {
            player: Some(Vector::ZERO),
            ..Mock::default()
        };
        let mut w = fresh();
        w.set_waypoint(&mut host, Vector::new(100.0, 0.0, 0.0), true, 0, 1);
        assert!(w.reached, "at most 100 m");
        w.set_waypoint(&mut host, Vector::new(100.5, 0.0, 0.0), true, 0, 2);
        assert!(!w.reached);
    }

    #[test]
    fn render_scales_by_distance_and_reaches_within_150_m() {
        let mut host = Mock {
            player: Some(Vector::ZERO),
            waypoints: vec![waypoint(1000.0, 1)],
            ..Mock::default()
        };
        let mut w = fresh();
        w.select_player_waypoint(&mut host, 0);
        w.render(&mut host, 0.0);
        assert_eq!(w.scale, 1.0);
        assert!(!w.reached);
        host.player = Some(Vector::new(1000.0, 160.0, 0.0));
        w.render(&mut host, 0.0);
        assert_eq!((w.scale, w.reached), (1.0, false), "160 m");
        host.player = Some(Vector::new(1000.0, 50.0, 0.0));
        w.render(&mut host, 0.0);
        assert!((w.scale - 0.5).abs() < 1e-6, "{}", w.scale);
        assert!(w.reached);
        assert_eq!(host.voices, 1);
        assert_eq!(w.object, None, "a reached player waypoint is let go");
    }

    #[test]
    fn a_reached_best_path_point_stays_and_scales_to_zero_inside_15_m() {
        let at = Vector::new(500.0, 0.0, 0.0);
        let mut host = Mock {
            player: Some(Vector::new(500.0, 100.0, 0.0)),
            best: vec![(Some((at, 1)), None)],
            system: 1,
            ..Mock::default()
        };
        let mut w = fresh();
        w.select_best_path(&mut host, 0);
        assert!(w.reached, "set at 100 m");
        host.player = Some(Vector::new(500.0, 10.0, 0.0));
        w.render(&mut host, 0.0);
        assert_eq!(w.scale, 0.0, "inside 15 m");
        assert_eq!(host.voices, 0, "already reached when set");
        assert_eq!(w.object, Some(101));
    }

    #[test]
    fn reaching_removes_the_entry_at_its_index_index_plus_one_times() {
        // The reference removes entry `Index` itself `Index + 1` times:
        // the entry and those after it (its comment says before it).
        let mut host = Mock {
            player: Some(Vector::ZERO),
            waypoints: vec![
                waypoint(1000.0, 1),
                waypoint(2000.0, 2),
                waypoint(3000.0, 3),
                waypoint(4000.0, 4),
            ],
            ..Mock::default()
        };
        let mut w = fresh();
        w.select_player_waypoint(&mut host, 1);
        host.log.clear();
        host.player = Some(Vector::new(2140.0, 0.0, 0.0));
        w.render(&mut host, 0.0);
        assert_eq!(host.voices, 1);
        let ids: Vec<i32> = host.waypoints.iter().map(|r| r.auto_id).collect();
        assert_eq!(ids, [1, 4]);
        assert_eq!(
            host.log,
            ["release 101", "spawn waypoint_target0 as 102", "target 102"],
            "the entry now at the index becomes the waypoint"
        );
        assert_eq!((w.index, w.id), (1, 4));
    }

    #[test]
    fn a_lost_target_or_entry_drops_the_waypoint() {
        let mut host = Mock {
            player: Some(Vector::ZERO),
            waypoints: vec![waypoint(1000.0, 1)],
            ..Mock::default()
        };
        let mut w = fresh();
        w.select_player_waypoint(&mut host, 0);
        host.target = Some(7);
        w.render(&mut host, 0.0);
        assert!(!w.active, "the player targets something else");
        assert_eq!(w.object, Some(101), "the solar stays");
        host.target = Some(101);
        w.active = true;
        host.waypoints.clear();
        host.log.clear();
        w.render(&mut host, 0.0);
        assert_eq!(host.log, ["release 101"]);
        assert_eq!(w.object, None);
    }

    #[test]
    fn a_lost_best_path_point_moves_on_to_the_first_point() {
        let at = Vector::new(500.0, 0.0, 0.0);
        let mut host = Mock {
            player: Some(Vector::ZERO),
            best: vec![
                (Some((at, 1)), None),
                (Some((Vector::new(900.0, 0.0, 0.0), 1)), None),
            ],
            system: 1,
            ..Mock::default()
        };
        let mut w = fresh();
        w.select_best_path(&mut host, 1);
        assert!(!w.user);
        assert_eq!((w.index, w.id), (1, 1));
        // The record moves more than 4 m away.
        host.best[1].0 = Some((Vector::new(905.0, 0.0, 0.0), 1));
        host.log.clear();
        w.render(&mut host, 0.0);
        assert_eq!(
            host.log,
            ["release 101", "spawn waypoint_target0 as 102", "target 102"]
        );
        assert_eq!(host.objects.get(&102), Some(&at));
        // Within 4 m, in the player's system: kept.
        host.best[0].0 = Some((Vector::new(503.0, 0.0, 0.0), 1));
        host.log.clear();
        w.render(&mut host, 0.0);
        assert!(host.log.is_empty());
        // In another system: lost.
        host.best[0].0 = Some((at, 2));
        host.best[1].0 = None;
        w.render(&mut host, 0.0);
        assert!(host.log.contains(&"release 102".to_string()));
    }

    #[test]
    fn a_best_path_point_on_an_object_targets_it() {
        let mut host = Mock {
            player: Some(Vector::ZERO),
            best: vec![(Some((Vector::ZERO, 1)), Some(55))],
            ..Mock::default()
        };
        let mut w = fresh();
        w.select_best_path(&mut host, 0);
        w.select_best_path(&mut host, 1);
        assert_eq!(host.log, ["target 55"]);
        assert_eq!(w.object, None);
    }

    #[test]
    fn without_a_waypoint_the_first_player_waypoint_within_300_m_is_reached() {
        let mut host = Mock {
            player: Some(Vector::new(2100.0, 0.0, 0.0)),
            waypoints: vec![
                waypoint(1000.0, 1),
                waypoint(2000.0, 2),
                waypoint(3000.0, 3),
            ],
            ..Mock::default()
        };
        let mut w = fresh();
        w.render(&mut host, 0.0);
        assert_eq!(host.voices, 1);
        assert_eq!(host.waypoints.len(), 1);
        assert_eq!(host.waypoints[0].auto_id, 3);
    }

    #[test]
    fn the_solar_spins_250_degrees_a_second_about_y() {
        let mut host = Mock {
            player: Some(Vector::ZERO),
            waypoints: vec![waypoint(1000.0, 1)],
            ..Mock::default()
        };
        let mut w = fresh();
        w.select_player_waypoint(&mut host, 0);
        w.render(&mut host, 0.36);
        assert!((w.spin_angle - 90.0).abs() < 1e-4);
        let m = host.orientation.expect("spun");
        assert!(m.m[0][0].abs() < 1e-6 && (m.m[0][2] - 1.0).abs() < 1e-6);
        assert!((m.m[2][0] + 1.0).abs() < 1e-6 && m.m[1][1] == 1.0);
    }

    #[test]
    fn the_reset_hook_clears_the_target_only_for_a_live_targeted_waypoint() {
        let mut host = Mock {
            player: Some(Vector::ZERO),
            waypoints: vec![waypoint(1000.0, 1)],
            ..Mock::default()
        };
        let mut w = fresh();
        w.on_player_waypoints_cleared(&mut host);
        assert!(host.log.is_empty());
        w.select_player_waypoint(&mut host, 0);
        host.log.clear();
        w.on_player_waypoints_cleared(&mut host);
        assert_eq!(host.log, ["clear"]);
        assert!(w.is_waypoint_at(&host, Vector::new(1001.9, 0.0, 0.0)));
        assert!(!w.is_waypoint_at(&host, Vector::new(1002.0, 0.0, 0.0)));
    }
}
