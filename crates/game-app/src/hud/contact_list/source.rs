//! The contact list's [`ContactSource`] over the running client: the
//! client's objects (`ClientObjects`) and, in single player, the shared
//! world's objects behind them, read once per rebuild; and the rows'
//! looks ([`read_looks`]), read every frame the list draws.

use std::collections::BTreeMap;

use game_sim::ai::world::AiWorld;
use game_sim::equip::types;
use game_sim::object::{KindData, ObjHandle, World, class};

use super::label::{NameSource, RowLook, ShipName, SimpleName};
use super::rebuild::{ContactObject, ContactPlayer, ContactSource, NavPoint, NavWaypoint};
use crate::best_path::{NavView, WorldPlaces, resolve_object, resolve_position};
use crate::objects::{ClientObjectKind, ClientObjects, GameobjKey};
use neuron_core::math::Vector;

/// `Vibe::GetAffiliation`'s "no group".
const NO_AFFILIATION: u32 = 0xffff_ffff;

/// The objects the rebuild reads, taken from the world.
#[derive(Debug, Default)]
pub struct WorldContacts {
    paused: bool,
    player: Option<ContactPlayer>,
    ships: Vec<ContactObject>,
    loot: Vec<ContactObject>,
    large: Vec<ContactObject>,
    spatial: Vec<(ContactObject, f32)>,
    all: BTreeMap<u32, ContactObject>,
    watch: Vec<ContactObject>,
    system: u32,
    waypoints: Vec<NavWaypoint>,
    best_path: Option<NavPoint>,
    hud_waypoint: Option<Vector>,
    /// The client objects' attitude caches.
    cache: crate::objects::AttitudeCache,
}

/// `GetAttitudeClass(player, object)`: the object's attitude toward the
/// player, -1 at or below -0.6, 1 at or above 0.6, else (or failed) 0.
/// The contact list reads it through the client object's cache
/// ([`crate::objects::AttitudeCache`]).
pub(crate) fn attitude_class(world: &World, object: ObjHandle, player: Option<ObjHandle>) -> i32 {
    let Some(player) = player else {
        return 0;
    };
    match world.attitude(object, player) {
        Some(a) if a <= -0.6 => -1,
        Some(a) if a >= 0.6 => 1,
        _ => 0,
    }
}

/// One object as the rebuild reads it; `None` when the world has none.
fn contact_object(
    world: &mut World,
    h: ObjHandle,
    player: Option<ObjHandle>,
    player_group: u32,
    visited: &BTreeMap<u32, u8>,
    large_solar: bool,
) -> Option<ContactObject> {
    let attitude = attitude_class(world, h, player);
    let (radius, center) = world.physical_radius_r(h);
    let o = world.get(h)?;
    let id = o.simple.id;
    let ship = o.is(class::SHIP);
    let equipped = o.as_equipped();
    let cloak = equipped.map(|e| e.cloak_percent);
    let vibe = equipped.map(|e| e.vibe);
    let solar = match &o.data {
        KindData::Solar(s) => Some((s.parent_nickname, s.visit_value)),
        _ => None,
    };
    let (is_player, group) = o
        .as_ship()
        .map_or((false, 0), |s| (s.is_player, s.group_id));
    let type_bits = o.is(class::SIMPLE).then_some(o.simple.type_bits);
    let position = o.engine.position;
    let archetype = o.archetype;
    let data = world.data();
    let veilborn = o.is(class::EQ_OBJ)
        && (data
            .archetypes
            .ships
            .get(&archetype)
            .map(|s| s.eq_obj.veilborn)
            .or_else(|| {
                data.archetypes
                    .solars
                    .get(&archetype)
                    .map(|s| s.eq_obj.veilborn)
            })
            .unwrap_or(false));
    // `HudIsUnvisitedSolar`: a solar whose visit flags (the map's and its
    // own) lack bit 0; the watch-listed exception has no watch list yet.
    let unvisited = o.is(class::SOLAR)
        && solar.is_some_and(|(_, own)| (visited.get(&id).copied().unwrap_or(0) | own) & 1 == 0);
    let other_player_kind = if group != 0 && group == player_group {
        0xf
    } else {
        0xe
    };
    let affiliation = if ship {
        vibe.and_then(|v| match world.vibes().0.affiliation(v, false) {
            (0, g) if g != NO_AFFILIATION => Some(g),
            _ => None,
        })
    } else {
        None
    };
    Some(ContactObject {
        id,
        ship,
        cloak,
        solar_with_parent: solar.is_some_and(|(parent, _)| parent != 0),
        type_bits,
        is_player,
        position,
        center,
        radius,
        attitude,
        affiliation,
        veilborn,
        other_player_kind,
        unvisited,
        large_solar,
        client_key: None,
    })
}

impl WorldContacts {
    /// The client's objects as the rebuild reads them, the player's ship
    /// `ship` and the visit map `visited` (`SetPlayerVisitFlags`).
    pub fn read(
        world: &mut World,
        objects: &ClientObjects,
        visited: &BTreeMap<u32, u8>,
        ship: Option<ObjHandle>,
        group: &[u32],
        paused: bool,
    ) -> Self {
        let mut out = Self {
            paused,
            cache: objects.attitude_cache.share(),
            ..Self::default()
        };
        let player_group = ship
            .and_then(|h| world.get(h))
            .and_then(|o| o.as_ship())
            .map_or(0, |s| s.group_id);
        let read = |world: &mut World, key: GameobjKey| -> Option<ContactObject> {
            let h = objects.get(key)?.handle?;
            let mut c = contact_object(
                world,
                h,
                ship,
                player_group,
                visited,
                objects.is_large_solar(key),
            )?;
            c.client_key = Some(key);
            Some(c)
        };
        for (key, o) in objects.iter() {
            // `ClientObjDb_FindObject(id, 0)` never answers with a field's
            // rock (bucket 8), and no page lists one.
            if o.kind == ClientObjectKind::Asteroid {
                continue;
            }
            if let Some(c) = read(world, key) {
                match o.kind {
                    ClientObjectKind::Ship => out.ships.push(c.clone()),
                    ClientObjectKind::Loot => out.loot.push(c.clone()),
                    _ => {}
                }
                out.all.insert(c.id, c);
            }
        }
        for &key in objects.large_solars() {
            if let Some(c) = read(world, key) {
                out.large.push(c);
            }
        }
        out.watch = objects
            .watch_list
            .iter()
            .filter_map(|id| out.all.get(id).cloned())
            .collect();
        if let Some(spatial) = objects.spatial() {
            for entry in spatial {
                if let Some(c) = read(world, entry.key) {
                    out.spatial.push((c, entry.radius));
                }
            }
        }
        if let Some(h) = ship {
            let target = world
                .inspect(h)
                .and_then(|i| i.ship)
                .and_then(|s| s.target)
                .and_then(|t| world.get(t))
                .map(|t| t.simple.id);
            let scanner_range = world
                .get(h)
                .and_then(|o| o.as_equipped())
                .and_then(|e| e.equipment.first(types::SCANNER))
                .map(|s| s.id)
                .and_then(|id| world.radar_range(h, id));
            // The formation list's ships: the leader, then its followers,
            // or on a remote server the player's group, each with its
            // client object (`AddShipEntry` of `ClientObjDb_FindObject(id,
            // 1)`) and a ship.
            let members = if world.config().single_player {
                crate::player_behavior::formation_members(world, Some(h))
            } else {
                crate::player_behavior::group_members(world, Some(h), objects, group)
            };
            let formation = members
                .into_iter()
                .filter_map(|m| {
                    let id = world.get(m)?.simple.id;
                    let (key, _) = objects.find(id, 1)?;
                    read(world, key)
                })
                .filter(|c| c.ship)
                .collect();
            if let Some(o) = world.get(h) {
                out.player = Some(ContactPlayer {
                    id: o.simple.id,
                    position: o.engine.position,
                    target,
                    scanner_range,
                    formation,
                });
            }
        }
        out
    }
}

impl WorldContacts {
    /// The HUD waypoint's position while it is live and targeted (what
    /// `IsWaypointAt` compares).
    #[must_use]
    pub fn with_hud_waypoint(mut self, position: Option<Vector>) -> Self {
        self.hud_waypoint = position;
        self
    }

    /// The route state the rebuild reads: the player's system (the ship's),
    /// the player's waypoints with their objects, and the best path's first
    /// point resolved (`BestPathWaypointResolveObject`,
    /// `BestPathWaypointResolvePosition`).
    #[must_use]
    pub fn with_nav(
        mut self,
        world: &World,
        objects: &ClientObjects,
        ship: Option<ObjHandle>,
        nav: &mut NavView<'_>,
    ) -> Self {
        self.system = ship
            .and_then(|h| world.get(h))
            .map_or(0, |o| o.physical.system);
        self.waypoints = (0..nav.waypoints.count())
            .filter_map(|i| nav.waypoints.get(i32::try_from(i).ok()?))
            .map(|r| NavWaypoint {
                pos: r.pos,
                system: r.system_id,
                object_id: r.object_id,
                auto_id: r.auto_id,
                object: (r.object_id != 0)
                    .then(|| self.all.get(&r.object_id).cloned())
                    .flatten(),
            })
            .collect();
        let places = WorldPlaces {
            world,
            objects,
            system: self.system,
        };
        self.best_path = nav.best_paths.waypoint(0).map(|wp| {
            let object = resolve_object(wp, nav.resolver, &places);
            NavPoint {
                object: object.and_then(|id| self.all.get(&id).cloned()),
                position: resolve_position(wp, nav.resolver, &places),
            }
        });
        self
    }
}

/// What `IsEntryTarget` reads at the draw (D2003): the player's waypoint
/// records (their positions, objects and `AutoId`s), the best path's first
/// point (its resolved object id and position) and the live HUD waypoint,
/// read each frame without the rebuild's scan of the system.
pub fn waypoint_targets(
    world: &World,
    objects: &ClientObjects,
    ship: Option<ObjHandle>,
    nav: &mut NavView<'_>,
    hud_waypoint: Option<Vector>,
) -> super::rebuild::WaypointTargets {
    let system = ship
        .and_then(|h| world.get(h))
        .map_or(0, |o| o.physical.system);
    let waypoints = (0..nav.waypoints.count())
        .filter_map(|i| nav.waypoints.get(i32::try_from(i).ok()?))
        .map(|r| NavWaypoint {
            pos: r.pos,
            system: r.system_id,
            object_id: r.object_id,
            auto_id: r.auto_id,
            object: None,
        })
        .collect();
    let places = WorldPlaces {
        world,
        objects,
        system,
    };
    let best_path_first = nav.best_paths.waypoint(0).map(|wp| NavPoint {
        object: resolve_object(wp, nav.resolver, &places).map(|id| ContactObject {
            id,
            ..ContactObject::default()
        }),
        position: resolve_position(wp, nav.resolver, &places),
    });
    super::rebuild::WaypointTargets {
        waypoints,
        best_path_first,
        hud_waypoint,
    }
}

impl ContactSource for WorldContacts {
    fn paused(&self) -> bool {
        self.paused
    }
    fn player(&self) -> Option<ContactPlayer> {
        self.player.clone()
    }
    fn ships(&self) -> Vec<ContactObject> {
        self.ships.clone()
    }
    fn loot(&self) -> Vec<ContactObject> {
        self.loot.clone()
    }
    fn large_solars(&self) -> Vec<ContactObject> {
        self.large.clone()
    }
    /// The partition's entries whose sphere meets the query's, in the
    /// partition's order (the reference's `QuerySphere` walks its tree;
    /// the client's partition is a list, D2003).
    fn spatial(&self, center: Vector, radius: f32) -> Vec<ContactObject> {
        self.spatial
            .iter()
            .filter(|(c, r)| {
                let dx = f64::from(c.position.x) - f64::from(center.x);
                let dy = f64::from(c.position.y) - f64::from(center.y);
                let dz = f64::from(c.position.z) - f64::from(center.z);
                (dx * dx + dy * dy + dz * dz).sqrt() <= f64::from(radius) + f64::from(*r)
            })
            .map(|(c, _)| c.clone())
            .collect()
    }
    fn find(&self, id: u32) -> Option<ContactObject> {
        self.all.get(&id).cloned()
    }
    fn player_system(&self) -> u32 {
        self.system
    }
    fn player_waypoints(&self) -> Vec<NavWaypoint> {
        self.waypoints.clone()
    }
    fn best_path_first(&self) -> Option<NavPoint> {
        self.best_path.clone()
    }
    fn hud_waypoint(&self) -> Option<Vector> {
        self.hud_waypoint
    }
    fn watch_list(&self) -> Vec<ContactObject> {
        self.watch.clone()
    }
    /// The object's client cache (`GetCachedAttitude`), refreshed from the
    /// attitude read this rebuild.
    fn cached_attitude(&self, o: &ContactObject) -> i32 {
        match o.client_key {
            Some(key) => self.cache.get(key, o.attitude),
            None => o.attitude,
        }
    }
}

/// What the draw reads of the rows' objects (by id, [`ContactEntry`]'s
/// `id`) this frame, each from the world: the reputation colour towards
/// the player's ship `ship`, whether it is a ship no player flies without
/// a faction, and what names it. A gone object has no look.
///
/// [`ContactEntry`]: super::rebuild::ContactEntry
pub fn read_looks(
    world: &mut World,
    ship: Option<ObjHandle>,
    ids: &[u32],
    visited: &BTreeMap<u32, u8>,
    system: u32,
    names: &mut crate::hud::target_view::SolarNames,
) -> BTreeMap<u32, RowLook> {
    use crate::hud::target_view;
    let mut looks = BTreeMap::new();
    let me = ship
        .and_then(|h| world.get(h))
        .map_or(Vector::ZERO, |o| o.engine.position);
    for &id in ids {
        if looks.contains_key(&id) {
            continue;
        }
        let Some(h) = world.find(id).filter(|&h| world.get(h).is_some()) else {
            continue;
        };
        let colour = crate::hud::reputation::hud_reputation_colour(world, ship, Some(h));
        let o = world.get(h).expect("found");
        let vibe = o.as_equipped().map(|e| e.vibe);
        let is_ship = o.is(class::SHIP);
        let simple = o.is(class::SIMPLE);
        let is_player = o.as_ship().is_some_and(|s| s.is_player);
        let type_bits = o.simple.type_bits;
        let unvisited = o.is(class::SOLAR)
            && match &o.data {
                KindData::Solar(s) => {
                    (visited.get(&id).copied().unwrap_or(0) | s.visit_value) & 1 == 0
                }
                _ => false,
            };
        let affiliation = vibe.map(|v| world.vibes().0.affiliation(v, false));
        let unaffiliated_npc = is_ship
            && !is_player
            && affiliation.is_none_or(|(result, group)| result != 0 || group == NO_AFFILIATION);
        let name = if is_ship {
            let short_name = match affiliation {
                Some((0, group)) => world.reputation().get_short_name(group),
                _ => 0,
            };
            NameSource::Ship(ShipName {
                is_player,
                short_name,
                names: vibe.and_then(|v| target_view::vibe_names(world, v)),
                ids_name: target_view::object_ids_name(world, h, system, names).unwrap_or(0),
                type_bits,
            })
        } else if simple {
            let caption = if type_bits & 0x80 != 0 {
                target_view::caption_object(world, h, me, system, names)
            } else {
                None
            };
            NameSource::Simple(SimpleName {
                type_bits,
                unvisited,
                ids_name: target_view::object_ids_name(world, h, system, names).unwrap_or(0),
                caption,
            })
        } else {
            NameSource::Other
        };
        looks.insert(
            id,
            RowLook {
                colour,
                unaffiliated_npc,
                name,
            },
        );
    }
    looks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::{ClientObject, ObjectPose, ObjectView};
    use crate::player_behavior::formation_tests::{formation, ship, world, world_of};

    struct NoPose;
    impl ObjectView for NoPose {
        fn pose(&self, _: &ClientObject) -> Option<ObjectPose> {
            None
        }
    }

    fn register(objects: &mut ClientObjects, world: &World, h: ObjHandle) {
        let id = world.get(h).unwrap().simple.id;
        let _ = objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &NoPose,
        );
    }

    fn formation_ids(world: &mut World, objects: &ClientObjects, me: ObjHandle) -> Vec<u32> {
        let contacts = WorldContacts::read(world, objects, &BTreeMap::new(), Some(me), &[], false);
        contacts
            .player()
            .unwrap()
            .formation
            .iter()
            .map(|c| c.id)
            .collect()
    }

    #[test]
    fn the_formation_rows_are_the_leader_then_its_followers_with_client_objects() {
        let mut world = world();
        let lead = ship(&mut world, 1);
        let me = ship(&mut world, 2);
        let wing = ship(&mut world, 3);
        let unseen = ship(&mut world, 4);
        let mut objects = ClientObjects::default();
        // Without a formation there are no rows.
        for h in [lead, me, wing] {
            register(&mut objects, &world, h);
        }
        assert!(formation_ids(&mut world, &objects, me).is_empty());
        // The leader, then the followers in slot order; one without a
        // client object (`ClientObjDb_FindObject` null) is left out.
        formation(&mut world, lead, &[wing, unseen, me]);
        assert_eq!(formation_ids(&mut world, &objects, me), vec![1, 3, 2]);
        // A leader without a client object leaves its followers listed.
        let mut no_leader = ClientObjects::default();
        for h in [me, wing] {
            register(&mut no_leader, &world, h);
        }
        assert_eq!(formation_ids(&mut world, &no_leader, me), vec![3, 2]);

        // The rebuild lists them only on the formation list.
        let contacts =
            WorldContacts::read(&mut world, &objects, &BTreeMap::new(), Some(me), &[], false);
        let rows = super::super::rebuild::rebuild(&contacts, 0, 2).unwrap();
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 3, 2]);
    }

    /// On a remote server the player's group is the formation: listed in
    /// its order with client objects, while the player's ship has a leader
    /// or heads the group; the panel's button needs two of its ships.
    #[test]
    fn the_players_group_is_a_remote_servers_formation() {
        use crate::player_behavior::formation_available;

        let mut world = world_of(false);
        let me = ship(&mut world, 1);
        let other = ship(&mut world, 2);
        let mut objects = ClientObjects::default();
        register(&mut objects, &world, me);
        let listed = |world: &mut World, objects: &ClientObjects, group: &[u32]| {
            let read =
                WorldContacts::read(world, objects, &BTreeMap::new(), Some(me), group, false);
            let rows = &read.player().unwrap().formation;
            let ids = rows.iter().map(|c| c.id).collect::<Vec<_>>();
            (
                ids,
                formation_available(world, Some(me), Some(objects), group),
            )
        };
        assert_eq!(listed(&mut world, &objects, &[]), (vec![], false));
        assert_eq!(listed(&mut world, &objects, &[1, 2]), (vec![1], false));
        register(&mut objects, &world, other);
        assert_eq!(listed(&mut world, &objects, &[1, 0, 2]), (vec![1, 2], true));
        // Another's group shows once the player's ship follows it.
        assert_eq!(listed(&mut world, &objects, &[2, 1]), (vec![], false));
        world
            .get_mut(me)
            .and_then(|o| o.as_ship_mut())
            .unwrap()
            .formation_leader = Some(other);
        assert_eq!(listed(&mut world, &objects, &[2, 1]), (vec![2, 1], true));
        assert_eq!(listed(&mut world, &objects, &[2, 3]), (vec![2], false));
    }
}
