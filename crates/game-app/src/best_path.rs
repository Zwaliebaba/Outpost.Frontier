//! The client's route state: the player's waypoints (`player_spawn.cpp`,
//! `G_PlayerWaypoints`) and the mission objectives' best path
//! (`best_path.cpp`, `G_BestPaths`), which the HUD's waypoint and contact
//! list and the NeuroNet's navigation map and mission log read.
//!
//! - [`PlayerWaypoints`]: up to 99 records of a position, its system, an
//!   object and an id one above the largest at insertion
//!   (`AddPlayerWaypointbaseline`, `RemovePlayerWaypointbaseline`,
//!   `ResetPlayerWaypointsbaseline`), and the tail tag the last record of a
//!   requested route takes (`RequestBestPathbaseline`).
//! - [`BestPaths`]: the missions' objective lists by mission id
//!   (`BestPathSetObjectives`, `BestPathReplaceObjective`,
//!   `BestPathSetObjectiveState`), read through the first mission's
//!   (`BestPathGetWaypointCount`, `BestPathGetWaypoint`, `BestPathGetFirst`,
//!   `BestPathFirstWaypointNotKind3`, `BestPathHasText`,
//!   `BestPathWaypointHash`), and a record's place
//!   (`BestPathWaypointResolvePosition`'s token walk: an object from its
//!   first base or reputation token, else its first navigation marker).
//!
//! `BestPathObjectivesChanged`'s story-star requests (a record's bits 0x80,
//! 0x20 and 0x10) are kept for the mission log's upkeep to take
//! ([`BestPaths::story_requests`]).

use std::collections::BTreeMap;

use game_sim::protocol::fmtstr::{FmtStr, FmtValue, TAG_BASE, TAG_NAV_MARKER, TAG_REP_INSTANCE};
use game_sim::protocol::to_client::SetMissionObjectives;
use neuron_core::math::Vector;

/// `RequestBestPathbaseline`'s 0x34-byte request: the spawn system
/// (`GetPlayerSpawnSystemIdbaseline`), 2, a zero byte, `from`, 0, the
/// player's system, `to`, 0 and `system` (the reference leaves bytes 9 to
/// 11 as stack garbage; they are zero here, as in the reference build).
#[must_use]
pub fn best_path_request(
    spawn: u32,
    from: Vector,
    player_system: u32,
    to: Vector,
    system: u32,
) -> Vec<u8> {
    let mut data = vec![0u8; 0x34];
    let mut put = |at: usize, word: u32| data[at..at + 4].copy_from_slice(&word.to_le_bytes());
    put(0x00, spawn);
    put(0x04, 2);
    put(0x0c, from.x.to_bits());
    put(0x10, from.y.to_bits());
    put(0x14, from.z.to_bits());
    put(0x1c, player_system);
    put(0x20, to.x.to_bits());
    put(0x24, to.y.to_bits());
    put(0x28, to.z.to_bits());
    put(0x30, system);
    data
}

/// `kMaxPlayerWaypoints`.
pub const MAX_PLAYER_WAYPOINTS: usize = 0x63;

/// `FPlayerWaypointRecord`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerWaypoint {
    pub pos: Vector,
    pub system_id: u32,
    pub object_id: u32,
    /// The largest id plus one at insertion.
    pub auto_id: i32,
}

/// `G_PlayerWaypoints` with its count, and `G_PlayerWaypointTailTag`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerWaypoints {
    records: Vec<PlayerWaypoint>,
    pub tail_tag: u32,
    /// A reset emptied the list: the HUD's waypoint runs
    /// `HudWaypointOnPlayerWaypointsCleared` at its next render (D2018).
    pub cleared: bool,
}

impl PlayerWaypoints {
    /// `GetPlayerWaypointCountbaseline`.
    #[must_use]
    pub fn count(&self) -> usize {
        self.records.len()
    }

    /// `GetPlayerWaypointbaseline`: `None` out of range.
    #[must_use]
    pub fn get(&self, index: i32) -> Option<&PlayerWaypoint> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.records.get(i))
    }

    /// `ResetPlayerWaypointsbaseline`: a non-empty list emptied; true when
    /// it was (the reference then runs `HudWaypointOnPlayerWaypointsCleared`).
    pub fn reset(&mut self) -> bool {
        if self.records.is_empty() {
            return false;
        }
        self.records.clear();
        self.cleared = true;
        true
    }

    /// `RemovePlayerWaypointbaseline`: the record at `index` removed, the
    /// later ones moved down.
    pub fn remove(&mut self, index: i32) {
        if let Some(i) = usize::try_from(index)
            .ok()
            .filter(|&i| i < self.records.len())
        {
            self.records.remove(i);
        }
    }

    /// `GetPlayerWaypointMaxIdbaseline`: the largest id, 0 for none.
    #[must_use]
    pub fn max_id(&self) -> i32 {
        self.records.iter().map(|r| r.auto_id).fold(0, i32::max)
    }

    /// `AddPlayerWaypointbaseline`: refused at 99 records or once the
    /// largest id reaches 99; otherwise appended with the next id.
    pub fn add(&mut self, pos: Vector, system_id: u32, object_id: u32) -> bool {
        if self.records.len() >= MAX_PLAYER_WAYPOINTS {
            return false;
        }
        let max_id = self.max_id();
        if max_id >= i32::try_from(MAX_PLAYER_WAYPOINTS).unwrap_or(i32::MAX) {
            return false;
        }
        self.records.push(PlayerWaypoint {
            pos,
            system_id,
            object_id,
            auto_id: max_id + 1,
        });
        true
    }

    /// `IClientImpl::SendCommonRequestBestPath`'s records: the list reset,
    /// then each record `{position, object (+0x0c), system (+0x10)}` of the
    /// block's count (at +4) from +0xc, the last with the tail tag for its
    /// object. Answers the block's no-path byte (+8) and whether the reset
    /// emptied a list.
    pub fn apply_best_path_block(&mut self, data: &[u8]) -> (u8, bool) {
        let dword = |at: usize| {
            data.get(at..at + 4)
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let no_path = data.get(8).copied().unwrap_or(0);
        let cleared = self.reset();
        let count = i32::from_le_bytes(dword(4).to_le_bytes());
        let mut at = 0xc;
        let mut index = 0;
        while index < count {
            let f = |o: usize| f32::from_bits(dword(at + o));
            let pos = Vector::new(f(0), f(4), f(8));
            let object = if index == count - 1 {
                self.tail_tag
            } else {
                dword(at + 0xc)
            };
            let _ = self.add(pos, dword(at + 0x10), object);
            at += 0x14;
            index += 1;
        }
        (no_path, cleared)
    }
}

/// `FBestPathWaypoint`: an objective's text and its record bits (the low
/// nibble the kind; 0x80, 0x20 and 0x10 one-shot requests).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BestPathWaypoint {
    pub marker: FmtStr,
    pub state: u32,
}

/// `FBestPath`: one mission's objectives, its title and text, and the byte
/// the navigation map's abort button reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BestPath {
    pub waypoints: Vec<BestPathWaypoint>,
    pub title: FmtStr,
    pub text: FmtStr,
    pub field_50: u8,
}

/// A story-star request of `BestPathObjectivesChanged`, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum StoryRequest {
    /// Bit 0x80: `StoryStarReset`.
    Reset,
    /// Bit 0x20: `StoryStarAddHistory(marker)`.
    AddHistory(FmtStr),
    /// Bit 0x10: `StoryStarPushPending(marker)`.
    PushPending(FmtStr),
}

/// Where a record's place comes from (`FindObjectToken`, then the first
/// navigation marker).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WaypointPlace {
    /// A base token (`'B'`): the solar docking at the base.
    Base(u32),
    /// A reputation token (`'R'`): the equipped object of the vibe.
    Rep(u32),
    /// A navigation marker (`'N'`): its system and position.
    Marker { system: u32, pos: Vector },
}

/// `G_BestPaths` and the flags `BestPathObjectivesChanged` raises.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BestPaths {
    pub paths: BTreeMap<u32, BestPath>,
    /// `G_bNavMapRouteChanged`.
    pub nav_map_route_changed: bool,
    /// How many times `BestPathObjectivesChanged` raised
    /// `G_bNavMapRouteChanged`: a navigation map that has not seen the
    /// count refreshes its objectives, which is how the reference's
    /// `RefreshObjectives` clears the flag.
    pub route_generation: u32,
    /// The story-star requests not yet taken.
    pub story_requests: Vec<StoryRequest>,
}

fn unflatten(bytes: &[u8]) -> FmtStr {
    FmtStr::unflatten(bytes).map(|(f, _)| f).unwrap_or_default()
}

impl BestPaths {
    /// `BestPathGetFirst`.
    #[must_use]
    pub fn first(&self) -> Option<&BestPath> {
        self.paths.values().next()
    }

    /// `BestPathGetWaypointCount`.
    #[must_use]
    pub fn waypoint_count(&self) -> usize {
        self.first().map_or(0, |p| p.waypoints.len())
    }

    /// `BestPathGetWaypoint`: `None` out of range.
    #[must_use]
    pub fn waypoint(&self, index: i32) -> Option<&BestPathWaypoint> {
        let i = usize::try_from(index).ok()?;
        self.first()?.waypoints.get(i)
    }

    /// `BestPathFirstWaypointNotKind3`: the first record whose bits are not
    /// 3, -1 for none.
    #[must_use]
    pub fn first_not_kind_3(&self) -> i32 {
        self.first()
            .and_then(|p| p.waypoints.iter().position(|w| w.state != 3))
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1)
    }

    /// `BestPathHasText`: the first mission has records and its text's
    /// mad-lib is neither 0 nor 1.
    #[must_use]
    pub fn has_text(&self) -> bool {
        self.first()
            .filter(|p| !p.waypoints.is_empty())
            .is_some_and(|p| p.text.mad_lib_id > 1)
    }

    /// `BestPathWaypointHash`: from the record's mad-lib, each value
    /// rotates the hash left by one and adds its dword, except reputation
    /// and navigation tokens, which only rotate; 0 without the record.
    #[must_use]
    pub fn waypoint_hash(&self, index: i32) -> u32 {
        let Some(w) = self.waypoint(index) else {
            return 0;
        };
        let mut hash = w.marker.mad_lib_id;
        for v in &w.marker.values {
            hash = hash.rotate_left(1);
            if let FmtValue::Value { tag, value, .. } = v
                && *tag != TAG_REP_INSTANCE
                && *tag != TAG_NAV_MARKER
            {
                hash = hash.wrapping_add(*value);
            }
        }
        hash
    }

    /// The tokens `BestPathWaypointResolvePosition` and
    /// `BestPathWaypointResolveObject` read: the first base or reputation
    /// token, then the first navigation marker.
    #[must_use]
    pub fn places(w: &BestPathWaypoint) -> (Option<WaypointPlace>, Option<WaypointPlace>) {
        let object = w.marker.values.iter().find_map(|v| match v {
            FmtValue::Value { tag, value, .. } if *tag == TAG_BASE => {
                Some(WaypointPlace::Base(*value))
            }
            FmtValue::Value { tag, value, .. } if *tag == TAG_REP_INSTANCE => {
                Some(WaypointPlace::Rep(*value))
            }
            _ => None,
        });
        let marker = w.marker.values.iter().find_map(|v| match v {
            FmtValue::NavMarker { data, .. } => Some(WaypointPlace::Marker {
                system: data[0],
                pos: Vector::new(
                    f32::from_bits(data[2]),
                    f32::from_bits(data[3]),
                    f32::from_bits(data[4]),
                ),
            }),
            _ => None,
        });
        (object, marker)
    }

    /// `BestPathSetObjectives` (`IClientImpl::SendServerSetMissionObjectives`):
    /// the map emptied; a title of mad-lib 0 or 1 while the player has
    /// waypoints and a field of 7 or 8 stops there; otherwise the mission's
    /// records, title, text and byte, then [`Self::objectives_changed`].
    pub fn set_objectives(&mut self, info: &SetMissionObjectives, waypoints: &mut PlayerWaypoints) {
        self.paths.clear();
        let title = unflatten(&info.text_a);
        if title.mad_lib_id <= 1 && waypoints.count() > 0 && matches!(info.state, 7 | 8) {
            return;
        }
        if !info.objectives.is_empty() {
            let path = BestPath {
                waypoints: info
                    .objectives
                    .iter()
                    .map(|o| BestPathWaypoint {
                        marker: unflatten(&o.text),
                        state: u32::from(o.state),
                    })
                    .collect(),
                title,
                text: unflatten(&info.text_b),
                #[allow(clippy::cast_possible_truncation)]
                field_50: info.state as u8,
            };
            self.paths.insert(info.field_00, path);
        }
        self.objectives_changed(waypoints);
    }

    /// `BestPathReplaceObjective`: the mission's path (made empty when it
    /// is not there, `operator[]`) has its record `index` take the text and
    /// the type. The reference writes the record unchecked; a record that
    /// is not there is left alone (D2021).
    pub fn replace_objective(&mut self, mission: u32, index: u32, text: &[u8], kind: u32) {
        let path = self.paths.entry(mission).or_default();
        if let Some(w) = usize::try_from(index)
            .ok()
            .and_then(|i| path.waypoints.get_mut(i))
        {
            w.marker = unflatten(text);
            w.state = kind;
        }
    }

    /// `BestPathSetObjectiveState`: a known mission's record `index` takes
    /// the state; an unknown mission changes nothing. The reference writes
    /// the record unchecked; a record that is not there is left alone
    /// (D2021).
    pub fn set_objective_state(&mut self, mission: u32, index: u32, state: u32) {
        if let Some(w) = self.paths.get_mut(&mission).and_then(|p| {
            usize::try_from(index)
                .ok()
                .and_then(|i| p.waypoints.get_mut(i))
        }) {
            w.state = state;
        }
    }

    /// `BestPathObjectivesChanged`: the navigation map's route and the
    /// contact list flagged; with a mission, the player's waypoints reset
    /// and each record's one-shot requests queued and cleared.
    pub fn objectives_changed(&mut self, waypoints: &mut PlayerWaypoints) {
        self.nav_map_route_changed = true;
        // The count also stands for `G_bHudContactListRefreshRequested`:
        // the contact list rebuilds when it sees a new one (PT50).
        self.route_generation = self.route_generation.wrapping_add(1);
        let Some(path) = self.paths.values_mut().next() else {
            return;
        };
        let _ = waypoints.reset();
        for w in &mut path.waypoints {
            if w.state & 0x80 != 0 {
                self.story_requests.push(StoryRequest::Reset);
            }
            if w.state & 0x20 != 0 {
                self.story_requests
                    .push(StoryRequest::AddHistory(w.marker.clone()));
            }
            if w.state & 0x10 != 0 {
                self.story_requests
                    .push(StoryRequest::PushPending(w.marker.clone()));
            }
            w.state &= 0xf;
        }
    }
}

/// What resolving a record's place reads of the client.
pub trait PlaceWorld {
    /// `GetPlayerStarSystemIdbaseline`.
    fn player_system(&self) -> u32;
    /// `Universe::get_base(base)`'s system, `None` without the base.
    fn base_system(&self, base: u32) -> Option<u32>;
    /// The first solar of the client's solar bucket whose docking base is
    /// `base` (`CEqObj` +0x160): its object id.
    fn solar_docking_at(&self, base: u32) -> Option<u32>;
    /// `ClientObjDb_FindEqObjByVibeId(vibe, 0)`: its object id.
    fn eq_obj_by_vibe(&self, vibe: u32) -> Option<u32>;
    /// The object is still there (the watcher has not let go of it).
    fn object_exists(&self, id: u32) -> bool;
    /// The object's position (`get_position`).
    fn object_position(&self, id: u32) -> Option<Vector>;
}

/// `G_BestPathBaseWatcher`, `G_BestPathBaseSystem`, `G_BestPathBaseId` and
/// `G_bBestPathBaseSearched`: the solar of the last base a record named.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BaseResolver {
    base_id: u32,
    system: u32,
    watched: Option<u32>,
    searched: bool,
}

impl BaseResolver {
    /// `SearchBaseSolar`: searched; the first solar docking at the base
    /// watched.
    fn search(&mut self, w: &dyn PlaceWorld) {
        self.searched = true;
        if let Some(id) = w.solar_docking_at(self.base_id) {
            self.watched = Some(id);
        }
    }

    /// The watched object while it is there.
    fn live(&self, w: &dyn PlaceWorld) -> Option<u32> {
        self.watched.filter(|&id| w.object_exists(id))
    }

    /// `ResolveBaseObject`: a new base resets the watch and, with the base
    /// in the player's system, searches; the same base is searched once
    /// when it is in the player's system and was not yet. A search that
    /// found nothing is not repeated until the base changes.
    pub fn resolve(&mut self, base: u32, w: &dyn PlaceWorld) -> Option<u32> {
        if self.base_id != base {
            self.base_id = base;
            self.system = 0;
            self.watched = None;
            self.searched = false;
            if let Some(system) = w.base_system(base) {
                self.system = system;
                if system != w.player_system() {
                    return self.live(w);
                }
                self.search(w);
            }
        }
        if self.system == w.player_system() && !self.searched {
            self.search(w);
        }
        self.live(w)
    }
}

/// `BestPathWaypointResolveObject`: the object the record's first base or
/// reputation token names.
pub fn resolve_object(
    waypoint: &BestPathWaypoint,
    resolver: &mut BaseResolver,
    w: &dyn PlaceWorld,
) -> Option<u32> {
    match BestPaths::places(waypoint).0? {
        WaypointPlace::Base(base) => resolver.resolve(base, w),
        WaypointPlace::Rep(vibe) => w.eq_obj_by_vibe(vibe),
        WaypointPlace::Marker { .. } => None,
    }
}

/// `BestPathWaypointResolvePosition`: the resolved object's position in the
/// player's system, else the first navigation marker's system and
/// position; `None` with neither.
pub fn resolve_position(
    waypoint: &BestPathWaypoint,
    resolver: &mut BaseResolver,
    w: &dyn PlaceWorld,
) -> Option<(Vector, u32)> {
    if let Some(pos) = resolve_object(waypoint, resolver, w).and_then(|id| w.object_position(id)) {
        return Some((pos, w.player_system()));
    }
    match BestPaths::places(waypoint).1? {
        WaypointPlace::Marker { system, pos } => Some((pos, system)),
        _ => None,
    }
}

/// The client's [`PlaceWorld`]: the shared world's objects behind the
/// client's (`ClientObjects`) and the universe's bases.
pub struct WorldPlaces<'a> {
    pub world: &'a game_sim::object::World,
    pub objects: &'a crate::objects::ClientObjects,
    pub system: u32,
}

impl PlaceWorld for WorldPlaces<'_> {
    fn player_system(&self) -> u32 {
        self.system
    }
    fn base_system(&self, base: u32) -> Option<u32> {
        self.world
            .data()
            .universe
            .bases
            .get(&base)
            .map(|b| b.system)
    }
    fn solar_docking_at(&self, base: u32) -> Option<u32> {
        self.objects
            .iter()
            .filter(|(_, o)| o.kind == crate::objects::ClientObjectKind::Solar)
            .filter_map(|(_, o)| self.world.get(o.handle?))
            .find(|w| w.as_equipped().is_some_and(|e| e.docking_base == base))
            .map(|w| w.simple.id)
    }
    fn eq_obj_by_vibe(&self, vibe: u32) -> Option<u32> {
        self.objects
            .iter()
            .filter_map(|(_, o)| self.world.get(o.handle?))
            .find(|w| {
                w.as_equipped()
                    .is_some_and(|e| e.vibe.cast_unsigned() == vibe)
            })
            .map(|w| w.simple.id)
    }
    fn object_exists(&self, id: u32) -> bool {
        self.objects
            .find(id, 0)
            .and_then(|(_, o)| self.world.get(o.handle?))
            .is_some()
    }
    fn object_position(&self, id: u32) -> Option<Vector> {
        let (_, o) = self.objects.find(id, 0)?;
        Some(self.world.get(o.handle?)?.engine.position)
    }
}

/// What the HUD reads of the route state each frame.
#[derive(Debug)]
pub struct NavView<'a> {
    pub waypoints: &'a PlayerWaypoints,
    pub best_paths: &'a BestPaths,
    pub resolver: &'a mut BaseResolver,
}

/// The targetable objects' waypoint inputs: every player waypoint, and
/// every best-path record as its resolvers answer.
pub fn nav_inputs(
    world: &game_sim::object::World,
    objects: &crate::objects::ClientObjects,
    system: u32,
    nav: &mut NavView<'_>,
) -> crate::hud::targetable_objects::contacts::NavInputs {
    use crate::hud::targetable_objects::contacts as c;
    let places = WorldPlaces {
        world,
        objects,
        system,
    };
    let player_waypoints = (0..nav.waypoints.count())
        .filter_map(|i| nav.waypoints.get(i32::try_from(i).ok()?))
        .map(|r| c::PlayerWaypoint {
            system_id: r.system_id,
            position: r.pos,
            object_id: r.object_id,
        })
        .collect();
    let best_path = (0..nav.best_paths.waypoint_count())
        .map(|i| {
            let wp = nav.best_paths.waypoint(i32::try_from(i).ok()?)?;
            Some(c::BestPathWaypoint {
                resolved: resolve_position(wp, nav.resolver, &places),
                object_id: resolve_object(wp, nav.resolver, &places).unwrap_or(0),
            })
        })
        .collect();
    c::NavInputs {
        player_waypoints,
        best_path,
    }
}

#[cfg(test)]
mod tests;
