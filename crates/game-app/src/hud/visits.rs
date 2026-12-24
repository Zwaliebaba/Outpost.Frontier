//! `HudCameraScanVisits` (`space_camera_game.cpp:579-768`), which the HUD
//! camera's update runs: once a second of capped frame time, outside the
//! letterbox, the solars near the player that are neither visited nor
//! never-to-be (visit bits 0 and 7) are marked visited when the player is
//! within their visit range, and the factions of the ships within radar
//! range are marked met, each told to the server
//! (`SetPlayerVisitFlagsbaseline` with the notice,
//! `FLPACKET_COMMON_SET_VISITED_STATE`). Between them the zones of the
//! system's zone tree within 7500 that are neither visited nor
//! never-to-be are marked visited when the player is inside the zone
//! grown by 7500.

use std::collections::{BTreeMap, BTreeSet};

use game_sim::equip::types;
use game_sim::object::{KindData, ObjHandle, World, class};
use neuron_core::math::Vector;

use crate::objects::{ClientObjectKind, ClientObjects, GameobjKey};

/// The radius factor of a solar's visit range.
const RADIUS_SCALE: f32 = 7.0;
/// The smallest visit range.
const MIN_RANGE: f32 = 10_000.0;
/// The range of a solar whose visit byte has bit 0x10.
const FLAG10_RANGE: f32 = 7_000.0;
/// The solars' query radius.
const SOLAR_QUERY_RADIUS: f32 = 20_000.0;
/// The zones' query radius and their margin.
const ZONE_QUERY_RADIUS: f32 = 7_500.0;
/// The radar range without a scanner.
const DEFAULT_RADAR_RANGE: f32 = 2_500.0;

/// The scan's state (`G_HudVisitScanClock`, the client objects' "counted"
/// byte, +0xa4).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VisitScan {
    clock: f32,
    counted: BTreeSet<GameobjKey>,
}

/// `SetPlayerVisitFlagsbaseline(id, flags, true)`: unless the entry has
/// every bit already, the flags stored (not OR-ed) and the one-entry
/// record for the server (count 1, the id, the byte) added to `notices`.
pub fn set_visit_flags(
    visited: &mut BTreeMap<u32, u8>,
    id: u32,
    flags: u8,
    notices: &mut Vec<Vec<u8>>,
) {
    if visited.get(&id).is_some_and(|&f| f & flags == flags) {
        return;
    }
    visited.insert(id, flags);
    let mut record = Vec::with_capacity(9);
    record.extend_from_slice(&1i32.to_le_bytes());
    record.extend_from_slice(&id.to_le_bytes());
    record.push(flags);
    notices.push(record);
}

impl VisitScan {
    /// One frame of the scan; the records to send the server, in order.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        frame_time: f64,
        letterbox: bool,
        world: &mut World,
        objects: &ClientObjects,
        ship: Option<ObjHandle>,
        visited: &mut BTreeMap<u32, u8>,
    ) -> Vec<Vec<u8>> {
        let mut notices = Vec::new();
        if letterbox {
            return notices;
        }
        let clock = frame_time + f64::from(self.clock);
        #[allow(clippy::cast_possible_truncation)]
        {
            self.clock = clock as f32;
        }
        if clock < 1.0 {
            return notices;
        }
        #[allow(clippy::cast_possible_truncation)]
        {
            self.clock = (f64::from(self.clock) - 1.0) as f32;
        }
        let Some(ship) = ship else {
            return notices;
        };
        let Some(me) = world.get(ship).map(|o| o.engine.position) else {
            return notices;
        };
        // Pass 1: the solars of the spatial bucket within 20000.
        if let Some(spatial) = objects.spatial() {
            for entry in spatial {
                if !within(entry.position, entry.radius, me, SOLAR_QUERY_RADIUS) {
                    continue;
                }
                let Some((h, o)) = objects
                    .get(entry.key)
                    .and_then(|c| c.handle)
                    .and_then(|h| Some((h, world.get(h)?)))
                else {
                    continue;
                };
                let KindData::Solar(solar) = &o.data else {
                    continue;
                };
                if !o.is(class::SOLAR) {
                    continue;
                }
                let visit = solar.visit_value;
                if visit & 0x81 != 0 {
                    continue;
                }
                let p = o.engine.position;
                let dx = f64::from(fdiff(p.x, me.x));
                let dy = f64::from(fdiff(p.y, me.y));
                let dz = f64::from(fdiff(p.z, me.z));
                let radius = world.centered_radius(h).map_or(0.0, |r| r.0);
                let gap = (dy * dy + dz * dz + dx * dx).sqrt() - f64::from(radius);
                let mut range = f64::from(radius) * f64::from(RADIUS_SCALE);
                if range < f64::from(MIN_RANGE) {
                    range = f64::from(MIN_RANGE);
                }
                if visit & 0x10 != 0 {
                    range = f64::from(FLAG10_RANGE);
                }
                if gap < range {
                    set_visit_flags(visited, o.simple.id, visit | 1, &mut notices);
                }
            }
        }
        // Pass 2: the system's zone tree (`GetZoneTree`) filled with the
        // zones within 7500; one neither visited nor never-to-be (visit
        // bits 0 and 7) with the player inside it grown by 7500
        // (`InZone`) is marked with its visit byte | 0x29. The system is
        // the player's ship's, the player's system in space.
        if let Some(system) = world.get(ship).map(|o| o.physical.system) {
            let marks: Vec<(u32, u8)> = {
                let universe = &world.data().universe;
                let near = game_sim::data::zone::query::Sphere {
                    center: me,
                    radius: ZONE_QUERY_RADIUS,
                };
                universe
                    .zones_found(system, |tree, found| {
                        tree.query_sphere(&near, found);
                    })
                    .into_iter()
                    .filter(|zone| zone.visit & 0x81 == 0 && zone.in_zone(me, ZONE_QUERY_RADIUS))
                    .map(|zone| (zone.nickname, zone.visit | 0x29))
                    .collect()
            };
            for (id, flags) in marks {
                set_visit_flags(visited, id, flags, &mut notices);
            }
        }
        // Pass 3: the factions of the ships within radar range.
        let radar = world
            .get(ship)
            .and_then(|o| o.as_equipped())
            .and_then(|e| e.equipment.first(types::SCANNER))
            .map(|s| s.id)
            .and_then(|id| world.radar_range(ship, id))
            .unwrap_or(DEFAULT_RADAR_RANGE);
        let range_sq = f64::from(radar) * f64::from(radar);
        // The byte is the object's own, so it goes with it (PT311).
        self.counted = objects
            .bucket(ClientObjectKind::Ship)
            .map(|(key, _)| key)
            .filter(|key| self.counted.contains(key))
            .collect();
        let ships: Vec<(GameobjKey, ObjHandle)> = objects
            .bucket(ClientObjectKind::Ship)
            .filter_map(|(k, c)| c.handle.map(|h| (k, h)))
            .collect();
        for (key, h) in ships {
            if self.counted.contains(&key) || h == ship {
                continue;
            }
            let Some(o) = world.get(h) else { continue };
            if !o.is(class::SHIP) {
                continue;
            }
            let Some(eq) = o.as_equipped() else { continue };
            if eq.cloak_percent >= 1.0 {
                continue;
            }
            let vibe = eq.vibe;
            let p = o.engine.position;
            let dx = f64::from(p.x) - f64::from(me.x);
            let dy = f64::from(p.y) - f64::from(me.y);
            let dz = f64::from(p.z) - f64::from(me.z);
            let dist_sq = dz * dz + dy * dy + dx * dx;
            // Strictly inside (an unordered compare is outside).
            if !matches!(
                range_sq.partial_cmp(&dist_sq),
                Some(std::cmp::Ordering::Greater)
            ) {
                continue;
            }
            self.counted.insert(key);
            let (result, affiliation) = world.vibes().0.affiliation(vibe, false);
            if result != 0 {
                continue;
            }
            let flags = visited.get(&affiliation).copied().unwrap_or(0);
            if flags & 1 != 0 {
                continue;
            }
            set_visit_flags(visited, affiliation, flags | 0x41, &mut notices);
        }
        notices
    }
}

/// `x - y` stored to a `float`.
#[allow(clippy::cast_possible_truncation)]
fn fdiff(a: f32, b: f32) -> f32 {
    (f64::from(a) - f64::from(b)) as f32
}

/// The spatial query's test: the entry's sphere meets the query's.
fn within(position: Vector, radius: f32, center: Vector, query: f32) -> bool {
    let dx = f64::from(position.x) - f64::from(center.x);
    let dy = f64::from(position.y) - f64::from(center.y);
    let dz = f64::from(position.z) - f64::from(center.z);
    (dx * dx + dy * dy + dz * dz).sqrt() <= f64::from(query) + f64::from(radius)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visit_is_stored_and_told_once() {
        let mut visited = BTreeMap::new();
        let mut notices = Vec::new();
        set_visit_flags(&mut visited, 7, 1, &mut notices);
        set_visit_flags(&mut visited, 7, 1, &mut notices);
        assert_eq!(visited.get(&7), Some(&1));
        assert_eq!(notices, [vec![1, 0, 0, 0, 7, 0, 0, 0, 1]]);
        // A plain store, not an OR.
        set_visit_flags(&mut visited, 7, 0x40, &mut notices);
        assert_eq!(visited.get(&7), Some(&0x40));
    }

    /// The scan's zone pass (`HudCameraScanVisits`' pass 2): of the
    /// system's zones within 7500, one neither visited nor never-to-be
    /// with the player inside it grown by 7500 is marked with its visit
    /// byte | 0x29; a zone visited (bit 0), never-to-be (bit 7) or too far
    /// is not.
    #[test]
    fn the_scan_marks_the_zones_the_player_is_in() {
        use std::sync::Arc;

        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::data::universe::System;
        use game_sim::data::zone::{Zone, ZoneShape};
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        use neuron_core::math::Matrix;

        const SYSTEM: u32 = 7;
        const ARCH: u32 = 0x1234;
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(ARCH, ship);
        let mut system = System {
            nickname_id: SYSTEM,
            nickname: game_sim::data::string_cache::CacheString::EMPTY,
            msg_id_prefix: Vec::new(),
            file: game_sim::data::string_cache::CacheString::EMPTY,
            strid_name: 0,
            ids_info: 0,
            visit: 0,
            nav_map_scale: 1.0,
            pos: Vector::ZERO,
            connections: Vec::new(),
            zones: Vec::new(),
            space_music: 0,
            zone_tree: Default::default(),
        };
        // (nickname, x, visit)
        for (nickname, x, visit) in [
            (0x101, 0.0, 0x20),
            (0x102, 0.0, 0x21),
            (0x103, 0.0, 0xa0),
            (0x104, 20_000.0, 0x20),
        ] {
            let mut zone = Zone::new(SYSTEM);
            zone.nickname = nickname;
            zone.shape = ZoneShape::Sphere;
            zone.size = Vector {
                x: 1000.0,
                y: 1000.0,
                z: 1000.0,
            };
            zone.pos.x = x;
            zone.visit = visit;
            data.universe.zones.insert(nickname, zone);
            system.zones.push(nickname);
        }
        data.universe.systems.insert(SYSTEM, system);
        let mut world = World::new(Arc::new(data), WorldConfig::default());
        world.load_system(SYSTEM);
        let ship = world
            .spawn_ship(
                SYSTEM,
                &ShipSpawn {
                    id: Some(11),
                    ..ShipSpawn::new(ARCH, 0, Vector::ZERO, Matrix::IDENTITY)
                },
            )
            .expect("the ship");
        let mut scan = VisitScan::default();
        let mut visited = BTreeMap::new();
        let objects = ClientObjects::default();
        let notices = scan.update(1.0, false, &mut world, &objects, Some(ship), &mut visited);
        assert_eq!(visited.get(&0x101), Some(&0x29));
        assert_eq!(notices, [vec![1, 0, 0, 0, 0x01, 0x01, 0, 0, 0x29]]);
        for zone in [0x102, 0x103, 0x104] {
            assert!(!visited.contains_key(&zone), "zone {zone:#x}");
        }
        // Under the letterbox, nothing.
        let mut visited = BTreeMap::new();
        let notices = scan.update(1.0, true, &mut world, &objects, Some(ship), &mut visited);
        assert!(notices.is_empty() && visited.is_empty());

        // The "counted" byte of a ship goes with its object (PT311).
        let mut objects = ClientObjects::default();
        let keys = [12, 13].map(|id| {
            objects.register(
                crate::objects::ClientObject {
                    id,
                    kind: ClientObjectKind::Ship,
                    archetype: ARCH,
                    handle: None,
                    remote_physics: false,
                },
                &world,
            )
        });
        scan.counted.extend(keys);
        objects.unregister(keys[0]);
        scan.update(1.0, false, &mut world, &objects, Some(ship), &mut visited);
        assert_eq!(scan.counted.iter().copied().collect::<Vec<_>>(), [keys[1]]);
    }
}
