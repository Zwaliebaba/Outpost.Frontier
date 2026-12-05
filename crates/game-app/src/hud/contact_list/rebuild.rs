//! `HUD_ContactList::RebuildContacts` (`hud_contact_list.cpp:1079-1755`)
//! over a [`ContactSource`], what the list reads of the player, the
//! client's objects and the world, and the entries' distances
//! (`FHudContactEntry::FHudContactEntry`).

use neuron_core::math::Vector;

/// `kDefaultRadarRange`: the range without a scanner, and the limit under
/// which a scanner's range bounds the search.
pub const DEFAULT_RADAR_RANGE: f32 = 2500.0;
/// `kNearRangeSq` (a `float`): 14000 squared.
pub const NEAR_RANGE_SQ: f64 = 196_000_000.0;
/// `kUnlimitedRange`: the limit of a search the scanner does not bound.
pub const UNLIMITED_RANGE: f32 = 1.0e30;
/// `kSpatialQueryRadius`.
pub const SPATIAL_QUERY_RADIUS: f32 = 14_000.0;

/// One object as the list reads it (`IObjRW`, its `CObject`, its client
/// object).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactObject {
    /// `get_id`.
    pub id: u32,
    /// The object is a ship (class 0x503).
    pub ship: bool,
    /// An equipped object (class 0x103), with its `CloakPercent`.
    pub cloak: Option<f32>,
    /// A solar (class 0x303) with a parent (`GetParentNickname` not empty).
    pub solar_with_parent: bool,
    /// A simple object (class 3): its `TypeBits`.
    pub type_bits: Option<u32>,
    /// `bIsPlayer` of a ship.
    pub is_player: bool,
    /// `WorldPosition` (`get_position`).
    pub position: Vector,
    /// `get_physical_radius_r`: the centre and the radius.
    pub center: Vector,
    pub radius: f32,
    /// `GetAttitudeClass(player, object)` when the object was read: -1
    /// hostile. The rebuild reads it through
    /// [`ContactSource::cached_attitude`].
    pub attitude: i32,
    /// `Reputation::Vibe::GetAffiliation` of a ship's vibe: `None` when it
    /// fails or gives no group (0xffffffff).
    pub affiliation: Option<u32>,
    /// `IsVeilbornEqObj`.
    pub veilborn: bool,
    /// `OtherPlayerKind` of a player's ship.
    pub other_player_kind: i32,
    /// `HudIsUnvisitedSolar`.
    pub unvisited: bool,
    /// `IsLargeSolarCandidate` (the spatial pass leaves it out).
    pub large_solar: bool,
    /// The client object's registration, which holds its attitude cache.
    pub client_key: Option<crate::objects::GameobjKey>,
}

/// The player, as the rebuild reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactPlayer {
    /// `get_id` of the player's object.
    pub id: u32,
    /// `get_position`.
    pub position: Vector,
    /// The ship's target's id.
    pub target: Option<u32>,
    /// `CEScanner::GetRadarRange` of the list's scanner.
    pub scanner_range: Option<f32>,
    /// Single player's formation: the leader's ship and its followers.
    pub formation: Vec<ContactObject>,
}

/// What `RebuildContacts` reads.
pub trait ContactSource {
    /// `ShouldSkipLocalServerTick`.
    fn paused(&self) -> bool;
    /// `GetPlayerObjRW` as a ship.
    fn player(&self) -> Option<ContactPlayer>;
    /// The client's ships (bucket 1), in link order.
    fn ships(&self) -> Vec<ContactObject>;
    /// The client's loot (bucket 7), in link order.
    fn loot(&self) -> Vec<ContactObject>;
    /// The large solars (`ClientObjDb_LargeSolarFirst` / `Next`).
    fn large_solars(&self) -> Vec<ContactObject>;
    /// The objects of the spatial bucket within `radius` of `center`, in
    /// the query's order.
    fn spatial(&self, center: Vector, radius: f32) -> Vec<ContactObject>;
    /// `ClientObjDb_FindObject(id, 0)`.
    fn find(&self, id: u32) -> Option<ContactObject>;
    /// `GetPlayerStarSystemIdbaseline`.
    fn player_system(&self) -> u32 {
        0
    }
    /// The player's waypoints (`GetPlayerWaypointbaseline`), in order.
    fn player_waypoints(&self) -> Vec<NavWaypoint> {
        Vec::new()
    }
    /// The best path's first point (`BestPathGetWaypoint(0)`) as its
    /// resolvers answer, `None` without a best path.
    fn best_path_first(&self) -> Option<NavPoint> {
        None
    }
    /// The HUD waypoint's position while it is live and targeted
    /// (`GetHudWaypoint()->IsWaypointAt`'s side).
    fn hud_waypoint(&self) -> Option<Vector> {
        None
    }
    /// The client's watch list (`GameobjWatchList`), in its order: each
    /// watched object still there.
    fn watch_list(&self) -> Vec<ContactObject> {
        Vec::new()
    }
    /// `FClientGameobj::GetCachedAttitude` of the object, called where the
    /// rebuild calls it (each call may advance the object's cache). The
    /// default is the attitude read.
    fn cached_attitude(&self, o: &ContactObject) -> i32 {
        o.attitude
    }
}

/// What `IsEntryTarget` reads of the waypoints for a waypoint's row: the
/// player's waypoints, the best path's first point and the HUD waypoint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaypointTargets {
    pub waypoints: Vec<NavWaypoint>,
    pub best_path_first: Option<NavPoint>,
    pub hud_waypoint: Option<Vector>,
}

impl WaypointTargets {
    /// The source's, as a rebuild reads them.
    pub fn of<S: ContactSource + ?Sized>(src: &S) -> Self {
        Self {
            waypoints: src.player_waypoints(),
            best_path_first: src.best_path_first(),
            hud_waypoint: src.hud_waypoint(),
        }
    }

    /// `IsEntryTarget` of a waypoint's row (kinds 4 and 3): the HUD
    /// waypoint on its position, or with `by_object` its object the
    /// target; false for another row or an index past the records.
    #[must_use]
    pub fn is_entry_target(&self, entry: &ContactEntry, target_id: u32, by_object: bool) -> bool {
        let Ok(index) = usize::try_from(entry.index) else {
            return false;
        };
        match entry.kind {
            4 => self.waypoints.get(index).is_some_and(|w| {
                is_waypoint_at(self.hud_waypoint, w.pos)
                    || (by_object && w.object_id != 0 && w.object_id == target_id)
            }),
            3 => self
                .best_path_first
                .as_ref()
                .filter(|_| index == 0)
                .is_some_and(|p| {
                    p.position
                        .is_some_and(|(pos, _)| is_waypoint_at(self.hud_waypoint, pos))
                        || (by_object && p.object.as_ref().is_some_and(|o| o.id == target_id))
                }),
            _ => false,
        }
    }
}

/// `HUD_Waypoint::IsWaypointAt(pos)` against the live waypoint at `at`:
/// x unrounded, y and z as floats, each below 2.
fn is_waypoint_at(at: Option<Vector>, pos: Vector) -> bool {
    let Some(w) = at else {
        return false;
    };
    let dx = f64::from(w.x) - f64::from(pos.x);
    let dy = w.y - pos.y;
    let dz = w.z - pos.z;
    dx.abs() < 2.0 && f64::from(dy).abs() < 2.0 && f64::from(dz).abs() < 2.0
}

/// A player waypoint as the list reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavWaypoint {
    pub pos: Vector,
    pub system: u32,
    /// The record's object id, 0 for none.
    pub object_id: u32,
    /// That object (`ClientObjDb_FindObject(id, 0)`), when found.
    pub object: Option<ContactObject>,
    /// `AutoId`: the number in the row's "Player Waypoint %d".
    pub auto_id: i32,
}

/// A best-path point as the list reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavPoint {
    /// `BestPathWaypointResolveObject`.
    pub object: Option<ContactObject>,
    /// `BestPathWaypointResolvePosition`: the position and its system.
    pub position: Option<(Vector, u32)>,
}

/// `FHudContactEntry`: a row of the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactEntry {
    /// The icon and tool tip row, 0 to 0xf.
    pub kind: i32,
    /// The object (none for a waypoint).
    pub object: Option<ContactObject>,
    /// `Distance`: to the surface of the object's sphere, at least 0.
    pub distance: f32,
    /// `Id`.
    pub id: u32,
    /// `Index`: a waypoint's.
    pub index: i32,
    /// `bWatchListed`.
    pub watch_listed: bool,
}

/// The state the entries' constructor reads (`G_ContactPlayerPos`,
/// `G_ContactTargetId`, `G_bContactTargetListed`).
struct Builder {
    player_id: u32,
    player_pos: Vector,
    target_id: u32,
    target_listed: bool,
    entries: Vec<ContactEntry>,
    hud_waypoint: Option<Vector>,
}

impl Builder {
    /// `FHudContactEntry(4, null, 0, 0, index)`: a player waypoint, its
    /// distance from the player (an object's truncated, less its radius);
    /// listed as the target when the HUD's waypoint sits on it or its
    /// record's object is the target (`IsEntryTarget`).
    fn push_waypoint(&mut self, index: i32, w: &NavWaypoint) {
        let p = self.player_pos;
        let dx = f64::from(w.pos.x) - f64::from(p.x);
        let dy = f64::from(w.pos.y) - f64::from(p.y);
        let dz = f64::from(w.pos.z) - f64::from(p.z);
        #[allow(clippy::cast_possible_truncation)]
        let mut distance = (dz * dz + dy * dy + dx * dx).sqrt() as f32;
        if w.object_id != 0
            && let Some(o) = &w.object
        {
            #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
            {
                distance = distance as i32 as f32;
                distance = (f64::from(distance) - f64::from(o.radius)) as f32;
            }
        }
        if !self.target_listed
            && (is_waypoint_at(self.hud_waypoint, w.pos)
                || (w.object_id != 0 && w.object_id == self.target_id))
        {
            self.target_listed = true;
        }
        self.entries.push(ContactEntry {
            kind: 4,
            object: None,
            distance: if distance < 0.0 { 0.0 } else { distance },
            id: 0,
            index,
            watch_listed: false,
        });
    }

    /// `FHudContactEntry(3, null, 0, 0, index)`: a best-path point; the
    /// target latch first (the HUD's waypoint on its resolved position, or
    /// its resolved object the target), then
    /// the distance to its position in the player's system (an object's
    /// truncated, less its radius), 0 without one.
    fn push_best_path(&mut self, index: i32, point: &NavPoint, system: u32) {
        if !self.target_listed
            && (point
                .position
                .is_some_and(|(p, _)| is_waypoint_at(self.hud_waypoint, p))
                || point
                    .object
                    .as_ref()
                    .is_some_and(|o| o.id == self.target_id))
        {
            self.target_listed = true;
        }
        let mut distance = 0.0;
        if let Some((pos, s)) = point.position
            && s == system
        {
            let p = self.player_pos;
            let dx = f64::from(pos.x) - f64::from(p.x);
            let dy = f64::from(pos.y) - f64::from(p.y);
            let dz = f64::from(pos.z) - f64::from(p.z);
            #[allow(clippy::cast_possible_truncation)]
            let (dxf, dyf, dzf) = (dx as f32, dy as f32, dz as f32);
            #[allow(clippy::cast_possible_truncation)]
            let mut d = (dz * f64::from(dzf)
                + f64::from(dyf) * f64::from(dyf)
                + f64::from(dxf) * f64::from(dxf))
            .sqrt() as f32;
            if let Some(o) = &point.object {
                #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                {
                    d = d as i32 as f32;
                    d = (f64::from(d) - f64::from(o.radius)) as f32;
                }
            }
            distance = if d < 0.0 { 0.0 } else { d };
        }
        self.entries.push(ContactEntry {
            kind: 3,
            object: None,
            distance,
            id: 0,
            index,
            watch_listed: false,
        });
    }

    /// `FHudContactEntry(kind, object, 0, 0, 0)` pushed back.
    fn push(&mut self, kind: i32, object: &ContactObject) {
        let id = object.id;
        if self.target_id == id {
            self.target_listed = true;
        }
        let mut distance = 0.0;
        if id != self.player_id {
            let dx = f64::from(object.center.x) - f64::from(self.player_pos.x);
            let dy = f64::from(object.center.y) - f64::from(self.player_pos.y);
            let dz = f64::from(object.center.z) - f64::from(self.player_pos.z);
            #[allow(clippy::cast_possible_truncation)]
            let d = ((dz * dz + dy * dy + dx * dx).sqrt() - f64::from(object.radius)) as f32;
            distance = if d < 0.0 { 0.0 } else { d };
        }
        self.entries.push(ContactEntry {
            kind,
            object: Some(object.clone()),
            distance,
            id,
            index: 0,
            watch_listed: false,
        });
    }
}

/// `x - y` stored to a `float`.
#[allow(clippy::cast_possible_truncation)]
fn fdiff(a: f32, b: f32) -> f64 {
    f64::from((f64::from(a) - f64::from(b)) as f32)
}

/// `|distance to the sphere|` against the range (the limited search).
fn gap_beyond(object: &ContactObject, me: Vector, limit: f32, rounded: bool) -> bool {
    let (dx, dy, dz) = if rounded {
        (
            fdiff(object.center.x, me.x),
            fdiff(object.center.y, me.y),
            fdiff(object.center.z, me.z),
        )
    } else {
        (
            f64::from(object.center.x) - f64::from(me.x),
            f64::from(object.center.y) - f64::from(me.y),
            f64::from(object.center.z) - f64::from(me.z),
        )
    };
    let gap = ((dx * dx + dy * dy + dz * dz).sqrt() - f64::from(object.radius)).abs();
    gap > f64::from(limit)
}

/// The kind of a ship (`AddShipEntry`'s test).
fn ship_kind(o: &ContactObject) -> i32 {
    let bits = o.type_bits.unwrap_or(0);
    if o.is_player {
        o.other_player_kind
    } else if bits & 0x42_0000 != 0 {
        8
    } else if o.veilborn {
        0xa
    } else if bits & 0x10_0000 != 0 {
        9
    } else if bits & 0x20_0000 != 0 {
        5
    } else {
        0
    }
}

/// The solars' passes (the large solars and the spatial query): which
/// entry an object gives, if any. `large` selects the large pass's
/// differences and its "all or loot" test for the 0x2000 type.
fn solar_entry(
    o: &ContactObject,
    attitude: i32,
    me: Vector,
    filter: i32,
    solars_shown: bool,
    large: bool,
) -> Option<i32> {
    let (dx, dy, dz) = if large {
        (
            fdiff(o.position.x, me.x),
            fdiff(o.position.y, me.y),
            fdiff(o.position.z, me.z),
        )
    } else {
        (
            f64::from(o.position.x) - f64::from(me.x),
            f64::from(o.position.y) - f64::from(me.y),
            f64::from(o.position.z) - f64::from(me.z),
        )
    };
    let dist_sq = dx * dx + dy * dy + dz * dz;
    let near = attitude == -1 && filter == 0 && dist_sq < NEAR_RANGE_SQ;
    let shown = solars_shown || near;
    let bits = o.type_bits.unwrap_or(0);
    if bits & 0x60_0de3 != 0 {
        if o.unvisited {
            return None;
        }
        return if bits & 0x80 != 0 {
            (dist_sq < NEAR_RANGE_SQ && shown).then_some(7)
        } else if bits & 3 != 0 {
            shown.then_some(1)
        } else if bits & 0x20_0000 != 0 {
            None
        } else if bits & 0xc40 != 0 {
            shown.then_some(6)
        } else {
            shown.then_some(2)
        };
    }
    // Not nearer (or unordered): left out.
    if !matches!(
        dist_sq.partial_cmp(&NEAR_RANGE_SQ),
        Some(std::cmp::Ordering::Less)
    ) {
        return None;
    }
    if o.veilborn && filter != 3 {
        return (attitude == -1 || solars_shown).then_some(0xa);
    }
    if bits & 0x9010 != 0 {
        return (!o.unvisited && shown).then_some(0xc);
    }
    if bits & 0x2000 != 0 {
        let allowed = if large {
            shown
        } else {
            filter == 3 || filter == 4 || near
        };
        return (!o.unvisited && allowed).then_some(0xd);
    }
    None
}

/// `RebuildContacts`: `None` while the local server's tick is skipped (the
/// list keeps its rows). `filter` is `FilterMode`, `panel_mode` the
/// target panel's `GetMode(false)`. The client's watch list is not kept
/// yet (D2003): none is listed.
#[must_use]
pub fn rebuild(
    src: &dyn ContactSource,
    filter: i32,
    panel_mode: i32,
    single_player: bool,
) -> Option<Vec<ContactEntry>> {
    if src.paused() {
        return None;
    }
    let Some(player) = src.player() else {
        return Some(Vec::new());
    };
    let me = player.position;
    let mut b = Builder {
        player_id: player.id,
        player_pos: me,
        target_id: 0,
        target_listed: false,
        entries: Vec::new(),
        hud_waypoint: src.hud_waypoint(),
    };
    let best_path = src.best_path_first();
    // The best path's first point's object is left out: its row is the
    // best path's.
    let mut exclude = 0u32;
    if filter == 0 || filter == 4 {
        b.target_id = player.target.unwrap_or(0);
        if let Some(o) = best_path.as_ref().and_then(|p| p.object.as_ref()) {
            exclude = o.id;
        }
    }
    let range = player.scanner_range.unwrap_or(DEFAULT_RADAR_RANGE);
    let (limited, limit) = if range < DEFAULT_RADAR_RANGE {
        (true, range)
    } else {
        (false, UNLIMITED_RANGE)
    };
    #[allow(clippy::cast_possible_truncation)]
    let range_sq = (f64::from(range) * f64::from(range)) as f32;

    if panel_mode == 2 {
        // The formation list: single player's leader and followers; the
        // multiplayer group is P5.10's.
        if single_player {
            for o in &player.formation {
                let kind = ship_kind(o);
                b.push(kind, o);
            }
        }
    } else {
        if filter == 0 || filter == 1 || filter == 4 {
            for ship in src.ships() {
                if !ship.ship || ship.cloak.is_some_and(|c| c >= 1.0) || ship.id == exclude {
                    continue;
                }
                let is_me = ship.id == player.id;
                let mut in_range = false;
                if !is_me {
                    let dx = fdiff(ship.position.x, me.x);
                    let dy = fdiff(ship.position.y, me.y);
                    let dz = fdiff(ship.position.z, me.z);
                    in_range = dy * dy + dz * dz + dx * dx < f64::from(range_sq);
                }
                if !in_range && (!ship.is_player || is_me) {
                    continue;
                }
                let attitude = src.cached_attitude(&ship);
                if !ship.is_player && ship.affiliation.is_none() {
                    continue;
                }
                if ship.is_player {
                    if filter == 0 || filter == 4 {
                        b.push(ship.other_player_kind, &ship);
                    }
                    continue;
                }
                let bits = ship.type_bits.unwrap_or(0);
                let kind = if bits & 0x42_0000 != 0 {
                    8
                } else if bits & 0x10_0000 != 0 {
                    9
                } else if bits & 0x20_0000 != 0 {
                    5
                } else if ship.veilborn {
                    0xa
                } else {
                    0
                };
                if attitude == -1 || filter == 1 || filter == 4 {
                    b.push(kind, &ship);
                }
            }
        }
        if filter == 3 || filter == 4 {
            for loot in src.loot() {
                if loot.id == exclude {
                    continue;
                }
                if limited {
                    if gap_beyond(&loot, me, limit, true) {
                        continue;
                    }
                } else {
                    let dx = fdiff(loot.position.x, me.x);
                    let dy = fdiff(loot.position.y, me.y);
                    let dz = fdiff(loot.position.z, me.z);
                    if dx * dx + dy * dy + dz * dz > NEAR_RANGE_SQ {
                        continue;
                    }
                }
                b.push(0xb, &loot);
            }
        }
        if filter != 1 {
            let solars_shown = filter == 2 || filter == 4;
            for solar in src.large_solars() {
                if solar.cloak.is_some_and(|c| c >= 1.0) || solar.solar_with_parent {
                    continue;
                }
                if solar.id == exclude {
                    continue;
                }
                if limited && gap_beyond(&solar, me, limit, true) {
                    continue;
                }
                let attitude = src.cached_attitude(&solar);
                if let Some(kind) = solar_entry(&solar, attitude, me, filter, solars_shown, true) {
                    b.push(kind, &solar);
                }
            }
            for o in src.spatial(me, SPATIAL_QUERY_RADIUS) {
                if o.large_solar || o.id == exclude {
                    continue;
                }
                if o.cloak.is_some_and(|c| c >= 1.0) || o.type_bits.is_none() {
                    continue;
                }
                if o.solar_with_parent {
                    continue;
                }
                if limited && gap_beyond(&o, me, limit, false) {
                    continue;
                }
                let attitude = src.cached_attitude(&o);
                if let Some(kind) = solar_entry(&o, attitude, me, filter, solars_shown, false) {
                    b.push(kind, &o);
                }
            }
        }
        // The waypoints: the first of the player's in this system, then
        // the best path's first point on an object or in this system.
        if filter == 0 || filter == 4 {
            let system = src.player_system();
            if let Some((i, w)) = src
                .player_waypoints()
                .iter()
                .enumerate()
                .find(|(_, w)| w.system == system)
            {
                b.push_waypoint(i32::try_from(i).unwrap_or(i32::MAX), w);
            }
            if let Some(point) = &best_path
                && (point.object.is_some() || point.position.is_some_and(|(_, s)| s == system))
            {
                b.push_best_path(0, point, system);
            }
        }
    }

    // The client's watch list: a watched object the filter allows gets a
    // row (at distance 0, as `FHudContactEntry(kind, object, 0, 0, 0)`
    // makes it), or the watch-list byte of the row already listing it.
    for o in src.watch_list() {
        if o.id == exclude {
            continue;
        }
        let Some(kind) = classify(&o) else {
            continue;
        };
        let allowed = match filter {
            3 => kind == 0xb,
            1 => matches!(kind, 0 | 5 | 8 | 9 | 0xa),
            2 => matches!(kind, 1 | 2 | 6 | 7 | 0xc | 0xd),
            _ => true,
        };
        if !allowed {
            continue;
        }
        if let Some(e) = b
            .entries
            .iter_mut()
            .find(|e| e.object.as_ref().is_some_and(|x| x.id == o.id))
        {
            e.watch_listed = true;
        } else {
            if o.id == b.target_id {
                b.target_listed = true;
            }
            b.entries.push(ContactEntry {
                kind,
                object: Some(o.clone()),
                distance: 0.0,
                id: o.id,
                index: 0,
                watch_listed: true,
            });
        }
    }

    // The player's target when nothing listed it.
    if panel_mode != 2
        && (filter == 0 || filter == 4)
        && let Some(target) = player.target
        && !b.target_listed
        && let Some(o) = src.find(target)
        && let Some(kind) = classify(&o)
    {
        b.push(kind, &o);
    }

    let mut entries = b.entries;
    if panel_mode != 2 {
        // `list::sort`: stable, ascending.
        entries.sort_by(|l, r| {
            l.distance
                .partial_cmp(&r.distance)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    Some(entries)
}

/// `ClassifyContact`: the row kind of an object, `None` for -1.
#[must_use]
pub fn classify(o: &ContactObject) -> Option<i32> {
    let bits = o.type_bits?;
    if o.ship {
        return Some(ship_kind(o));
    }
    let kind = if bits & 0x80 != 0 {
        7
    } else if bits & 3 != 0 {
        1
    } else if bits & 0xc40 != 0 {
        6
    } else if bits & 0x60_0de0 != 0 {
        2
    } else if bits & 0x9010 != 0 {
        0xc
    } else if bits & 0x2000 != 0 {
        0xd
    } else if bits & 0x1000_0000 != 0 {
        0xb
    } else {
        return None;
    };
    Some(kind)
}

/// The range text: metres under 2000, "N.NK" under 10000, "NK" under
/// 99999, else `None` (ids 0x3ce).
#[must_use]
pub fn range_text(distance: f32) -> Option<String> {
    let metres = neuron_core::num::trunc_to_i32(f64::from(distance));
    if metres < 2000 {
        Some(format!("{metres}"))
    } else if metres < 10_000 {
        Some(format!("{}.{}K", metres / 1000, (metres % 1000) / 100))
    } else if metres < 99_999 {
        Some(format!("{}K", metres / 1000))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fixed {
        player: ContactPlayer,
        solars: Vec<ContactObject>,
        system: u32,
        waypoints: Vec<NavWaypoint>,
        best: Option<NavPoint>,
        hud: Option<Vector>,
        /// Found by id but outside the query.
        far: Vec<ContactObject>,
        watch: Vec<ContactObject>,
    }

    impl ContactSource for Fixed {
        fn paused(&self) -> bool {
            false
        }
        fn player(&self) -> Option<ContactPlayer> {
            Some(self.player.clone())
        }
        fn ships(&self) -> Vec<ContactObject> {
            Vec::new()
        }
        fn loot(&self) -> Vec<ContactObject> {
            Vec::new()
        }
        fn large_solars(&self) -> Vec<ContactObject> {
            Vec::new()
        }
        fn spatial(&self, _: Vector, _: f32) -> Vec<ContactObject> {
            self.solars.clone()
        }
        fn find(&self, id: u32) -> Option<ContactObject> {
            self.solars
                .iter()
                .chain(&self.far)
                .find(|o| o.id == id)
                .cloned()
        }
        fn player_system(&self) -> u32 {
            self.system
        }
        fn player_waypoints(&self) -> Vec<NavWaypoint> {
            self.waypoints.clone()
        }
        fn best_path_first(&self) -> Option<NavPoint> {
            self.best.clone()
        }
        fn hud_waypoint(&self) -> Option<Vector> {
            self.hud
        }
        fn watch_list(&self) -> Vec<ContactObject> {
            self.watch.clone()
        }
    }

    fn solar(id: u32, type_bits: u32, x: f32, radius: f32, unvisited: bool) -> ContactObject {
        ContactObject {
            id,
            type_bits: Some(type_bits),
            position: Vector::new(x, 0.0, 0.0),
            center: Vector::new(x, 0.0, 0.0),
            radius,
            unvisited,
            ..ContactObject::default()
        }
    }

    /// One NPC ship whose attitude read is `attitude`, through a cache.
    struct CachedShip {
        attitude: std::cell::Cell<i32>,
        cache: crate::objects::AttitudeCache,
        key: crate::objects::GameobjKey,
    }

    impl ContactSource for CachedShip {
        fn paused(&self) -> bool {
            false
        }
        fn player(&self) -> Option<ContactPlayer> {
            Some(ContactPlayer {
                id: 1,
                ..ContactPlayer::default()
            })
        }
        fn ships(&self) -> Vec<ContactObject> {
            vec![ContactObject {
                id: 2,
                ship: true,
                position: Vector::new(100.0, 0.0, 0.0),
                center: Vector::new(100.0, 0.0, 0.0),
                attitude: self.attitude.get(),
                affiliation: Some(5),
                client_key: Some(self.key),
                ..ContactObject::default()
            }]
        }
        fn loot(&self) -> Vec<ContactObject> {
            Vec::new()
        }
        fn large_solars(&self) -> Vec<ContactObject> {
            Vec::new()
        }
        fn spatial(&self, _: Vector, _: f32) -> Vec<ContactObject> {
            Vec::new()
        }
        fn find(&self, _: u32) -> Option<ContactObject> {
            None
        }
        fn cached_attitude(&self, o: &ContactObject) -> i32 {
            self.cache.get(o.client_key.unwrap(), o.attitude)
        }
    }

    #[test]
    fn the_important_filter_lists_a_ship_by_its_cached_attitude() {
        let mut objects = crate::objects::ClientObjects::default();
        let key = objects.register(
            crate::objects::ClientObject {
                id: 2,
                kind: crate::objects::ClientObjectKind::Ship,
                archetype: 0,
                handle: None,
                remote_physics: false,
            },
            &(),
        );
        let src = CachedShip {
            attitude: std::cell::Cell::new(-1),
            cache: objects.attitude_cache.share(),
            key,
        };
        let listed = || rebuild(&src, 0, 0, true).unwrap().len();
        assert_eq!(listed(), 1);
        // No longer hostile: the cache keeps it for one more rebuild after
        // its first refresh, then refreshes and keeps it for eight.
        src.attitude.set(0);
        assert_eq!(listed(), 1);
        assert_eq!(listed(), 0);
        src.attitude.set(-1);
        for _ in 0..8 {
            assert_eq!(listed(), 0);
        }
        assert_eq!(listed(), 1);
    }

    #[test]
    fn the_range_text_steps_from_metres_to_kilometres() {
        assert_eq!(range_text(1999.9).as_deref(), Some("1999"));
        assert_eq!(range_text(2345.0).as_deref(), Some("2.3K"));
        assert_eq!(range_text(12_000.0).as_deref(), Some("12K"));
        assert_eq!(range_text(99_999.0), None);
    }

    #[test]
    fn the_all_filter_lists_visited_solars_nearest_first() {
        let src = Fixed {
            player: ContactPlayer {
                id: 1,
                ..ContactPlayer::default()
            },
            solars: vec![
                solar(10, 0x100, 3000.0, 500.0, false),
                solar(11, 0x80, 1000.0, 200.0, false),
                // An unvisited station and a ring beyond 14000 are left out.
                solar(12, 0x100, 2000.0, 100.0, true),
                solar(13, 0x80, 15_000.0, 100.0, false),
            ],
            ..Fixed::default()
        };
        let rows = rebuild(&src, 4, 0, true).expect("not paused");
        let ids: Vec<(i32, u32, f32)> = rows.iter().map(|e| (e.kind, e.id, e.distance)).collect();
        assert_eq!(ids, [(7, 11, 800.0), (2, 10, 2500.0)]);
        // The "important" filter shows neither.
        assert!(rebuild(&src, 0, 0, true).unwrap().is_empty());
    }

    #[test]
    fn the_first_waypoint_in_the_system_and_the_best_paths_point_are_listed() {
        let station = solar(20, 0x100, 5000.0, 300.0, false);
        let src = Fixed {
            player: ContactPlayer {
                id: 1,
                target: Some(20),
                ..ContactPlayer::default()
            },
            system: 7,
            waypoints: vec![
                NavWaypoint {
                    pos: Vector::new(100.0, 0.0, 0.0),
                    system: 8,
                    ..NavWaypoint::default()
                },
                NavWaypoint {
                    pos: Vector::new(0.0, 300.0, 400.0),
                    system: 7,
                    ..NavWaypoint::default()
                },
            ],
            // The best path's point on the station: its row is the point's,
            // and the station itself is left out.
            solars: vec![station.clone()],
            best: Some(NavPoint {
                object: Some(station),
                position: Some((Vector::new(5000.0, 0.0, 0.0), 7)),
            }),
            ..Fixed::default()
        };
        let rows = rebuild(&src, 4, 0, true).expect("not paused");
        let got: Vec<(i32, i32, f32)> =
            rows.iter().map(|e| (e.kind, e.index, e.distance)).collect();
        // The second waypoint (index 1, 500 away), then the point: 5000
        // truncated, less the station's 300.
        assert_eq!(got, [(4, 1, 500.0), (3, 0, 4700.0)]);
        // The "ships" filter lists no waypoint.
        assert!(
            rebuild(&src, 1, 0, true)
                .unwrap()
                .iter()
                .all(|e| e.kind != 3 && e.kind != 4)
        );
    }

    #[test]
    fn the_hud_waypoint_on_a_listed_waypoint_latches_the_target() {
        // The target (a solar outside the query) is listed at the end
        // unless a row latched it: here the HUD's waypoint sits on the
        // player waypoint (within 2 on each axis).
        let unlatched = Fixed {
            player: ContactPlayer {
                id: 1,
                target: Some(30),
                ..ContactPlayer::default()
            },
            system: 7,
            waypoints: vec![NavWaypoint {
                pos: Vector::new(0.0, 300.0, 400.0),
                system: 7,
                ..NavWaypoint::default()
            }],
            far: vec![solar(30, 0x100, 90_000.0, 10.0, false)],
            ..Fixed::default()
        };
        let kinds = |src: &Fixed| -> Vec<(i32, u32)> {
            rebuild(src, 4, 0, true)
                .unwrap()
                .iter()
                .map(|e| (e.kind, e.id))
                .collect()
        };
        let before = kinds(&unlatched);
        assert_eq!(before.iter().filter(|e| e.1 == 30).count(), 1, "{before:?}");
        let latched = Fixed {
            hud: Some(Vector::new(1.9, 301.0, 398.5)),
            ..unlatched
        };
        let after = kinds(&latched);
        assert_eq!(after.iter().filter(|e| e.1 == 30).count(), 0, "{after:?}");
        assert_eq!(after, [(4, 0)]);
    }

    #[test]
    fn a_watched_object_gets_a_row_at_distance_zero_or_marks_its_listed_row() {
        let near = solar(20, 0x100, 500.0, 10.0, false);
        let far = solar(30, 0x100, 90_000.0, 10.0, false);
        let src = Fixed {
            player: ContactPlayer {
                id: 1,
                ..ContactPlayer::default()
            },
            solars: vec![near.clone()],
            watch: vec![far, near],
            ..Fixed::default()
        };
        let rows: Vec<(u32, f32, bool)> = rebuild(&src, 4, 0, true)
            .unwrap()
            .iter()
            .map(|e| (e.id, e.distance, e.watch_listed))
            .collect();
        // The query's row for 20 is marked; 30 is added at 0 and sorts
        // first.
        assert_eq!(rows, [(30, 0.0, true), (20, 490.0, true)]);
        // The "ships" filter (1) leaves the watched solar out.
        assert!(
            rebuild(&src, 1, 0, true)
                .unwrap()
                .iter()
                .all(|e| e.id != 30)
        );
    }

    #[test]
    fn a_contact_is_classified_by_its_type_bits() {
        assert_eq!(classify(&solar(1, 0x2, 0.0, 0.0, false)), Some(1));
        assert_eq!(classify(&solar(1, 0x2000, 0.0, 0.0, false)), Some(0xd));
        assert_eq!(classify(&solar(1, 0, 0.0, 0.0, false)), None);
    }

    /// `IsEntryTarget` of the waypoint rows: the HUD waypoint on the
    /// record's position (within 2), or by object (not in filter mode 4)
    /// the record's object the target; an index past the records is not.
    #[test]
    fn a_waypoint_row_is_the_target_by_the_hud_waypoint_or_its_object() {
        let row = |kind: i32, index: i32| ContactEntry {
            kind,
            index,
            ..ContactEntry::default()
        };
        let mut t = WaypointTargets {
            waypoints: vec![NavWaypoint {
                pos: Vector::new(100.0, 0.0, 50.0),
                object_id: 9,
                ..NavWaypoint::default()
            }],
            best_path_first: Some(NavPoint {
                object: Some(ContactObject {
                    id: 12,
                    ..ContactObject::default()
                }),
                position: Some((Vector::new(-5.0, 0.0, 0.0), 1)),
            }),
            hud_waypoint: None,
        };
        assert!(!t.is_entry_target(&row(4, 0), 1, true));
        assert!(t.is_entry_target(&row(4, 0), 9, true));
        assert!(!t.is_entry_target(&row(4, 0), 9, false));
        assert!(t.is_entry_target(&row(3, 0), 12, true));
        assert!(!t.is_entry_target(&row(3, 0), 12, false));
        assert!(!t.is_entry_target(&row(4, 1), 9, true));
        t.hud_waypoint = Some(Vector::new(101.5, 0.0, 49.0));
        assert!(t.is_entry_target(&row(4, 0), 1, false));
        t.hud_waypoint = Some(Vector::new(-5.0, 1.0, 0.0));
        assert!(t.is_entry_target(&row(3, 0), 1, false));
        assert!(!t.is_entry_target(&row(5, 0), 12, true));
    }
}
