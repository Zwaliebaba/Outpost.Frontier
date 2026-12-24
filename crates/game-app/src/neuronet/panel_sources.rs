//! What the NeuroNet bar's panels read when the bar makes them
//! (`NN_MainButton::OnScaleFinished`), kept by the client from its own
//! state: the client's globals each panel's `Create` reads in the
//! reference, filled into the shared [`PanelInputs`] each frame.
//!
//! The reference reads its globals at the panel's `Create`; the client
//! keeps them here in the same state and the bar's maker reads the copy:
//!
//! - the infocard map (`G_InfocardMap`), loaded by `NnSystemInit`
//!   (`InfocardMapCreate`, `interface\InfocardMap.ini`) and freed by
//!   `NnSystemShutdown` ([`PanelSources::load_infocard_map`],
//!   [`PanelSources::free_infocard_map`]);
//! - the docked base's market (`GetClientLocationBaseMarket`), which the
//!   location controller fills with its `rand` draws as the base loads
//!   (`ClientMarketFill`); its dealers' view ([`MarketView`]) is built once
//!   per load, not per frame;
//! - the system object that is the docked base (`NN_Help::Create`'s two
//!   passes over the system's objects), read once per load;
//! - the player's money, ship, visit map and mission log, from the
//!   receiver's [`PlayerState`]; the mission log's history
//!   (`StoryStarLoadHistory`) read again only when the block changes;
//! - the reputation groups' names and the ship archetypes' types, from the
//!   game data once per server;
//! - the player's rank level (`G_PlayerRankLevel`), from the receiver's
//!   [`PlayerState`];
//! - the base's faction feeling (`NnDealer::GetBaseFactionFeeling`): the
//!   reputation group of the system object that docks with the player's
//!   base, read once per system and base, and the player's vibe's feeling
//!   towards it in the vibe store (in single player the world's, which
//!   the client shares with the server as Common's globals are).
//!
//! - the mission log's best path: the first route's markers
//!   (`G_BestPaths`), resolved as `StoryStarResolveIds` does.
//!
//! What the client cannot source yet stays the inputs' default (D1260): the
//! inventory's last filter. The mission briefing's
//! flag (`IsMissionBriefingNavMapUp`) is 0 whenever the bar makes a panel:
//! the briefing sets it only around its own navigation map's create.

use std::collections::BTreeMap;
use std::rc::Rc;

use game_sim::data::DataSource;
use game_sim::data::Reports;
use game_sim::data::config::GameData;
use game_sim::data::reputation::Reputation;
use game_sim::data::spatial::{BspPartition, SpatialPartition};
use game_sim::data::vibe::Vibes;
use neuron_core::id::create_id;

use super::PanelInputs;
use super::help::{self, InfocardMapEntry};
use super::market::MarketView;
use super::{navmap, story_star};
use crate::base::market::ClientMarket;
use crate::receiver::PlayerState;

/// `interface\InfocardMap.ini` (`FInfocardMap::Load`).
pub const INFOCARD_MAP_INI: &[u8] = b"interface\\InfocardMap.ini";
/// `LoadMissionCreatedSolars`'s file.
pub const MISSION_CREATED_SOLARS_INI: &[u8] = b"Universe\\MissionCreatedSolars.ini";

/// The client's state a frame's [`PanelSources::fill`] reads.
#[derive(Clone, Copy)]
pub struct PanelFrame<'a> {
    /// The session's game data, `None` without a session.
    pub data: Option<&'a GameData>,
    /// The session's data files (the system files), `None` without.
    pub source: Option<&'a dyn DataSource>,
    /// The client archetype companions (the solars' `shape_name`), `None`
    /// without.
    pub cli: Option<&'a crate::cli_arch::CliArchDb>,
    /// The server's identity (a new number for every server started).
    pub server: u64,
    /// The receiver's player state, `None` without a link.
    pub player: Option<&'a PlayerState>,
    /// The story star's data model; `None` reads the history from the
    /// player's mission-log block instead.
    pub story_star: Option<&'a crate::story_star_model::StoryStar>,
    /// `GetClientLocationCurrentBase`, 0 out of a base.
    pub base_id: u32,
    /// The location controller's count of base loads, which changes as
    /// a base loads and fills its market.
    pub base_loads: u32,
    /// `GetClientLocationBaseMarket(base_id)`: the loaded base's market.
    pub market: Option<&'a ClientMarket>,
    /// The player's system in space (`GetPlayerStarSystemIdbaseline`), 0
    /// for none.
    pub space_system: u32,
    /// In space, the player's ship's position (`GetPlayerObjRW`), `None`
    /// docked or without a ship.
    pub player_position: Option<neuron_core::math::Vector>,
    /// The ship view's model of the player's ship, `None` for none.
    pub ship_model: Option<&'a Rc<super::ship_hardpoints::ShipModel>>,
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// The vibe store with the reputation registry its reads use (in
    /// single player the session world's), `None` without.
    pub vibes: Option<(&'a Vibes, &'a Reputation)>,
    /// The player's vibe (`GetPlayerSpawnSystemIdbaseline`: the character
    /// selection's answer, -1 before it).
    pub player_vibe: i32,
    /// `GetPlayerBaseIdbaseline()`: the base the player is docked at (the
    /// character's, which the mission briefing's `SetPlayerBase` also
    /// sets), 0 in space.
    pub player_base: u32,
    /// In space, the player's ship's position and orientation (the space
    /// state's `SetPlayerLastPositionbaseline` and
    /// `SetPlayerLastOrientationbaseline` each frame), `None` without.
    pub player_pose: Option<(neuron_core::math::Vector, neuron_core::math::Matrix)>,
    /// `BestPathWaypointResolvePosition` of each record of the first route
    /// (`None` for no answer).
    pub route_positions: &'a [Option<(neuron_core::math::Vector, u32)>],
}

/// The reputation group name of the system object that docks with the
/// player's base (`GetBaseFactionFeeling`'s scan), for one system and base.
#[derive(Clone, Debug, Default)]
struct FeelingSource {
    server: u64,
    system: u32,
    base_id: u32,
    /// The object's `reputation`, `None` without a system or such object.
    reputation: Option<Vec<u8>>,
}

/// The docked base's sources, read once per load.
#[derive(Clone, Debug, Default)]
struct BaseSources {
    base_id: u32,
    loads: u32,
    market: Option<Rc<MarketView>>,
    /// The `ids_info`, the `visit` byte and the nickname's id of the system
    /// object that is the base ([`help::base_object`]).
    object: Option<(i32, u8, u32)>,
}

/// A position and its system.
type Place = (neuron_core::math::Vector, u32);

/// The client's copies of what the panels read (see the module's
/// documentation).
#[derive(Clone, Debug, Default)]
pub struct PanelSources {
    /// `G_InfocardMap`, while the NeuroNet system is up.
    pub infocard_map: Option<Rc<BTreeMap<u32, InfocardMapEntry>>>,
    base: Option<BaseSources>,
    /// The server whose game data the tables below came from.
    tables_server: Option<u64>,
    /// The mission log's block the history was read from.
    mission_log: Vec<u8>,
    /// The story star history's generation the copy was taken at.
    history_generation: Option<u32>,
    /// The base's feeling's system object.
    feeling: Option<FeelingSource>,
    /// The navigation map's system view of the system it shows (or will
    /// show), read once per system.
    navmap_system: Option<Rc<navmap::NavMapSystem>>,
    /// The zones of that system with its zone tree, read with it.
    navmap_zones: Option<Rc<navmap::NavMapZones>>,
    /// The universe as the map reads it, with the server it was read for.
    navmap_universe: Option<(u64, Rc<navmap::NavMapUniverse>)>,
    /// `G_NavMapRequestedSystem`: the system a focus request asks the map
    /// to open on, until the map shows it.
    pub navmap_request: Option<u32>,
    /// `G_NavMapRequestedPos`: the requested object's position, with the
    /// request.
    pub navmap_request_pos: Option<[f32; 3]>,
    /// The system the open map shows, `None` with no map.
    pub navmap_shown: Option<u32>,
    /// `G_MissionCreatedSolars`, read once (`G_bMissionCreatedSolarsLoaded`;
    /// empty without the file).
    mission_solars: Option<Vec<help::MissionCreatedSolar>>,
    /// `G_PlayerLastPosition`, `G_PlayerLastOrientation`: the player's
    /// ship as space last left it.
    last_pose: (neuron_core::math::Vector, neuron_core::math::Matrix),
    /// The navigation map's `CachedBasePosition` answers by server, system
    /// and base.
    base_places: BTreeMap<(u64, u32, u32), neuron_core::math::Vector>,
    /// The navigation map's `ResolveBestPathWaypoint` answers by server
    /// and record tokens (the system token's and the base token's ids).
    token_places: BTreeMap<(u64, Option<u32>, u32), Option<Place>>,
}

impl PanelSources {
    /// `InfocardMapCreate` (`NnSystemInit`): the map read through `source`
    /// unless it is already loaded; empty without the file.
    pub fn load_infocard_map(&mut self, source: Option<&dyn DataSource>) {
        if self.infocard_map.is_some() {
            return;
        }
        let text = source.and_then(|s| s.read(INFOCARD_MAP_INI));
        self.infocard_map = Some(Rc::new(
            text.map(|t| help::load_infocard_map(&t))
                .unwrap_or_default(),
        ));
    }

    /// `InfocardMapDestroy` (`NnSystemShutdown`).
    pub fn free_infocard_map(&mut self) {
        self.infocard_map = None;
    }

    /// The panels' inputs from the frame's state: the navigation map's and
    /// the information window's system (the base's when docked) and its
    /// name, the base's name, market and system object with the player's
    /// visit flags of it, the player's money and ship, the mission log's
    /// history, the visit map and the data's tables, and single player.
    pub fn fill(&mut self, frame: &PanelFrame<'_>, inputs: &mut PanelInputs) {
        let docked = frame.base_id != 0;
        let data = frame.data;
        let base = data.and_then(|d| d.universe.bases.get(&frame.base_id));
        let system = base.map_or(frame.space_system, |b| b.system);
        let system_name = data
            .and_then(|d| d.universe.systems.get(&system))
            .map_or(0, |s| s.strid_name);
        let base_name = base.map_or(0, |b| b.strid_name);
        let single_player = frame.single_player;

        // The docked base's market view and system object, once per load.
        if !docked {
            self.base = None;
        } else if self.base.as_ref().is_none_or(|b| {
            b.base_id != frame.base_id
                || b.loads != frame.base_loads
                || b.market.as_ref().map(|v| &v.market) != frame.market
        }) {
            let object = self.base_object(frame, system);
            self.base = Some(BaseSources {
                base_id: frame.base_id,
                loads: frame.base_loads,
                market: data
                    .zip(frame.market)
                    .map(|(d, m)| Rc::new(MarketView::build(d, m.clone()))),
                object,
            });
        }
        let player = frame.player;
        let visit = |id: u32| {
            player
                .and_then(|p| p.visited.get(&id))
                .copied()
                .unwrap_or(0)
        };

        inputs.navmap.player_system = system;
        inputs.navmap.player_system_name_ids = system_name;
        inputs.navmap.player_system_hidden = navmap::HIDDEN_SYSTEMS
            .iter()
            .any(|n| create_id(n) == system);
        inputs.navmap.player_system_nav_map_scale = data
            .and_then(|d| d.universe.systems.get(&system))
            .map(|s| s.nav_map_scale);
        // The player's waypoints (`GetPlayerWaypointbaseline`), each with its
        // system's name as `RefreshObjectives` asks `Universe::get_system`,
        // and the first route of `G_BestPaths` (`BestPathGetFirst`).
        inputs.navmap.waypoints = player.map_or_else(Vec::new, |p| {
            (0..p.waypoints.count())
                .filter_map(|i| p.waypoints.get(i32::try_from(i).ok()?))
                .map(|w| navmap::NavMapWaypoint {
                    auto_id: w.auto_id,
                    position: w.pos,
                    system: w.system_id,
                    system_name_ids: data
                        .and_then(|d| d.universe.systems.get(&w.system_id))
                        .map(|s| s.strid_name),
                    object_id: w.object_id,
                })
                .collect()
        });
        inputs.navmap.route = player.and_then(|p| p.best_paths.first().cloned());
        inputs.navmap.multiplayer = !frame.single_player;
        inputs.navmap.best_path_answer =
            player.map_or((0, 0), |p| (p.best_path_answers, p.nav_map_no_best_path));
        inputs.navmap.route_generation = player.map_or(0, |p| p.best_paths.route_generation);
        // The focus request the map opens on (`G_NavMapRequestedSystem`),
        // with its system's name and whether the map names it.
        inputs.navmap.requested = self.navmap_request.map(|requested| {
            (
                requested,
                navmap::NavMapSystemInfo {
                    name_ids: data
                        .and_then(|d| d.universe.systems.get(&requested))
                        .map_or(0, |s| s.strid_name),
                    hidden: navmap::HIDDEN_SYSTEMS
                        .iter()
                        .any(|n| create_id(n) == requested),
                },
            )
        });
        inputs.navmap.requested_pos = self.navmap_request.and(self.navmap_request_pos);
        // The system view's objects (`BuildSystemItems`' reads) of the
        // system the map shows, else the one it is asked to open on, else
        // the player's: read once per system, with the player's visit-map
        // flags of each.
        let shown = self
            .navmap_shown
            .filter(|&s| s != 0)
            .or(self.navmap_request)
            .unwrap_or(system);
        if self.navmap_system.as_ref().map(|s| s.system) != Some(shown) {
            self.navmap_system = Self::navmap_system(frame, shown).map(Rc::new);
        }
        inputs.navmap.system.clone_from(&self.navmap_system);
        // That system's zones (`GetZones`) and zone tree (`GetZoneTree`),
        // built once per system, with the visit map's flags of each zone.
        if self.navmap_zones.as_ref().map(|z| z.system) != Some(shown) {
            self.navmap_zones = data.map(|d| {
                let tree = d.universe.zone_tree(shown);
                let none = || SpatialPartition::Bsp(BspPartition::default());
                Rc::new(navmap::NavMapZones {
                    system: shown,
                    zones: d.universe.system_zones(shown).cloned().collect(),
                    tree: tree.map_or_else(none, |t| t.partition.clone()),
                })
            });
        }
        inputs.navmap.zones.clone_from(&self.navmap_zones);
        inputs.navmap.zone_visits = self.navmap_zones.as_ref().map_or_else(Vec::new, |z| {
            z.zones.iter().map(|zone| visit(zone.nickname)).collect()
        });
        // Each zone's population's feeling towards the player.
        inputs.navmap.zone_feels = self.navmap_zones.as_ref().map_or_else(Vec::new, |z| {
            z.zones
                .iter()
                .map(|zone| Self::zone_feel(frame, zone))
                .collect()
        });
        // The universe's systems (read once per server) with the visit-map
        // flags of each system, then of each connection's object.
        if self.navmap_universe.as_ref().map(|(s, _)| *s) != Some(frame.server) {
            self.navmap_universe = data.map(|d| (frame.server, Rc::new(Self::navmap_universe(d))));
        }
        inputs.navmap.universe = self.navmap_universe.as_ref().map(|(_, u)| Rc::clone(u));
        inputs.navmap.universe_visits =
            inputs.navmap.universe.as_ref().map_or_else(Vec::new, |u| {
                u.systems
                    .iter()
                    .map(|s| visit(s.id))
                    .chain(
                        u.systems.iter().flat_map(|s| {
                            s.connections.iter().map(|&(_, object, _)| visit(object))
                        }),
                    )
                    .collect()
            });
        inputs.navmap.object_visits = self.navmap_system.as_ref().map_or_else(Vec::new, |s| {
            s.objects.iter().map(|o| visit(o.id)).collect()
        });
        // `PlayerMapPosition`'s reads: the ship's last pose, and docked
        // (`IsPlayerDockedbaseline`) with a base in the universe the base's
        // `CachedBasePosition` in the player's system.
        if let Some(pose) = frame.player_pose {
            self.last_pose = pose;
        }
        let docked_base = frame.player_base & 0x3fff_ffff != 0;
        inputs.navmap.docked = docked_base;
        inputs.navmap.infocard_map.clone_from(&self.infocard_map);
        inputs.navmap.place = navmap::PlayerPlace {
            last_position: self.last_pose.0,
            last_orientation: self.last_pose.1,
            base_position: (docked_base
                && data.is_some_and(|d| d.universe.bases.contains_key(&frame.player_base)))
            .then(|| self.cached_base_position(frame, frame.player_base, frame.space_system)),
        };
        let positions = player
            .filter(|_| !frame.single_player)
            .map_or(&[][..], |p| &p.group_positions[..]);
        inputs.navmap.group = positions
            .iter()
            .filter_map(|p| self.group_member(frame, p))
            .collect();
        // Each route record's place: the client's answer, else the map's
        // own walk of its tokens.
        let records = inputs
            .navmap
            .route
            .as_ref()
            .map_or(&[][..], |r| &r.waypoints[..]);
        inputs.navmap.route_systems = records
            .iter()
            .map(|record| self.route_system(frame, record))
            .collect();
        inputs.navmap.route_positions = records
            .iter()
            .enumerate()
            .map(|(i, record)| {
                frame
                    .route_positions
                    .get(i)
                    .copied()
                    .flatten()
                    .or_else(|| self.resolve_tokens(frame, record))
            })
            .collect();

        inputs.help.docked = docked;
        inputs.help.base_id = frame.base_id;
        inputs.help.system_name_ids = system_name;
        inputs.help.base_name_ids = base_name;
        let object = self.base.as_ref().and_then(|b| b.object);
        inputs.help.base_ids_info = object.map_or(0, |(ids_info, _, _)| ids_info);
        inputs.help.visit_flags = object.map_or(0, |(_, flags, nickname)| flags | visit(nickname));
        inputs.help.infocard_map.clone_from(&self.infocard_map);
        inputs.help.infocard = object.and_then(|(ids_info, _, _)| {
            self.infocard_map
                .as_ref()
                .and_then(|m| m.get(&ids_info.cast_unsigned()))
                .copied()
        });
        inputs.help.player_position = frame.player_position.filter(|_| !docked);
        inputs.help.nav_map_scale = inputs.navmap.player_system_nav_map_scale;
        inputs.help.zone = inputs
            .help
            .player_position
            .zip(data)
            .and_then(|(pos, d)| zone_at(d, system, pos, &visit));

        let inventory = &mut inputs.inventory;
        inventory.market = self.base.as_ref().and_then(|b| b.market.clone());
        inventory.credits = player.map_or(0, |p| p.credits.cast_signed());
        inventory.ship_arch_id = player.map_or(0, |p| p.ship_arch);
        inventory.base_name_ids = base_name;
        inventory.single_player = single_player;
        inventory.max_player_ammo = data.map_or(0, |d| d.constants.general.max_player_ammo);
        inventory.rank_level = player.map_or(0, |p| p.rank_level);
        inventory.base_group = self.base_group(frame, system);
        inventory.base_feeling = Self::base_feeling(frame, inventory.base_group);
        let ship = data.and_then(|d| d.archetypes.ships.get(&inventory.ship_arch_id));
        inventory.hold_size = ship.map_or(0.0, |s| s.hold_size);
        inventory.packed_limits = ship.map(|s| (s.nanobot_limit, s.shield_battery_limit));
        let records = player.map_or(&[][..], |p| &p.equipment[..]);
        inventory.cargo_used = data.map_or(0.0, |d| cargo_space_occupied(d, records));
        inventory.carried = data.map_or_else(Default::default, |d| carried_counts(d, records));
        let market = frame.market;
        inventory.loadout = data.map_or_else(Vec::new, |d| loadout_rows(d, records, market));
        inventory.ammo_views = data.map_or_else(Default::default, |d| {
            inventory
                .loadout
                .iter()
                .filter_map(|r| r.ammo)
                .map(|ammo| (ammo, super::market::item_view(d, ammo, market)))
                .collect()
        });
        if let Some(model) = frame.ship_model
            && !Rc::ptr_eq(model, &inventory.ship_model)
        {
            inventory.ship_model = Rc::clone(model);
        }

        if let Some(model) = frame.story_star {
            if self.history_generation != Some(model.history_generation) {
                self.history_generation = Some(model.history_generation);
                inputs.story_star.history = model.history.iter().cloned().collect();
            }
        } else {
            let log = player.map_or(&[][..], |p| p.mission_log.as_slice());
            if log != self.mission_log.as_slice() {
                self.mission_log = log.to_vec();
                inputs.story_star.history = story_star::load_history(log);
            }
        }
        inputs.story_star.single_player = single_player;
        // The first best path's markers (`BestPathGetWaypoint`), through
        // `StoryStarResolveIds`, and whether `G_BestPaths` holds one.
        let route = player.and_then(|p| p.best_paths.first());
        inputs.story_star.has_best_path = route.is_some();
        inputs.story_star.best_path = route.map_or_else(Vec::new, |r| {
            r.waypoints
                .iter()
                .map(|w| {
                    let mut marker = w.marker.clone();
                    crate::story_star_model::resolve_ids_with(&mut marker, &mut |tag, id| {
                        data.map_or(Some(0), |d| {
                            let vibes = frame.vibes.map(|(v, _)| v);
                            crate::story_star_model::resolve_name(d, vibes, tag, id)
                        })
                    });
                    marker
                })
                .collect()
        });

        let info = &mut inputs.player_info;
        info.single_player = single_player;
        // `PlayerAffiliation`: on a remote server the player's vibe's.
        info.affiliation = match frame.vibes {
            Some((vibes, _)) if !single_player => vibes.affiliation(frame.player_vibe, false).1,
            _ => u32::MAX,
        };
        match player {
            Some(p) if p.visited != info.visit_flags => info.visit_flags.clone_from(&p.visited),
            None => info.visit_flags.clear(),
            Some(_) => {}
        }
        match data {
            Some(d) if self.tables_server != Some(frame.server) => {
                self.tables_server = Some(frame.server);
                info.group_names = d
                    .reputation
                    .groups()
                    .map(|(id, _)| (id, d.reputation.get_name(id)))
                    .collect();
                info.group_infocards = d
                    .reputation
                    .groups()
                    .map(|(id, _)| (id, d.reputation.get_info_card(id)))
                    .collect();
                info.ship_types = d
                    .archetypes
                    .ships
                    .iter()
                    .map(|(&id, ship)| (id, ship.eq_obj.root.object_type))
                    .collect();
            }
            _ => {}
        }
    }

    /// The reputation group of the player's base (`nn_dealer.cpp`
    /// 2000-2064): in the player's system (the base's when docked), the
    /// first system object that docks with the base, its name cut to
    /// `TString<16>` by `Reputation::get_id`. `None` without the system,
    /// such an object or a store.
    fn base_group(&mut self, frame: &PanelFrame<'_>, system: u32) -> Option<u32> {
        if self.feeling.as_ref().is_none_or(|f| {
            (f.server, f.system, f.base_id) != (frame.server, system, frame.base_id)
        }) {
            let reputation = Self::dock_object_reputation(frame, system);
            self.feeling = Some(FeelingSource {
                server: frame.server,
                system,
                base_id: frame.base_id,
                reputation,
            });
        }
        let name = self.feeling.as_ref()?.reputation.as_ref()?;
        Some(frame.vibes?.1.get_id(name))
    }

    /// `NnDealer::GetBaseFactionFeeling`: the player's vibe's feeling
    /// towards the base's `group` (`Vibe::GetGroupFeelingsTowards`); 1
    /// without a group, or when the store answers an error.
    fn base_feeling(frame: &PanelFrame<'_>, group: Option<u32>) -> f32 {
        let (Some(group), Some((vibes, reputation))) = (group, frame.vibes) else {
            return 1.0;
        };
        match vibes.group_feelings_towards(frame.player_vibe, group, reputation) {
            (0, feeling) => feeling,
            _ => 1.0,
        }
    }

    /// `BuildZoneShading`'s feeling of a zone's population towards the
    /// player: each entry's feeling (`GetGroupFeelingsTowards`; an entry
    /// that answers none is left out) by its weight, over the weights (1
    /// when they sum to 0 or there is no population).
    fn zone_feel(frame: &PanelFrame<'_>, zone: &game_sim::data::zone::Zone) -> f32 {
        let mut weighted = 0.0f32;
        let mut total = 0.0f32;
        if zone.population.is_empty() {
            total = 1.0;
        } else {
            for &(group, weight) in &zone.population {
                let Some((vibes, reputation)) = frame.vibes else {
                    continue;
                };
                let (status, feel) =
                    vibes.group_feelings_towards(frame.player_vibe, group, reputation);
                if status != 0 {
                    continue;
                }
                weighted = (f64::from(feel) * f64::from(weight) + f64::from(weighted)) as f32;
                total = (f64::from(weight) + f64::from(total)) as f32;
            }
            if total == 0.0 {
                total = 1.0;
            }
        }
        (f64::from(weighted) / f64::from(total)) as f32
    }

    /// The `reputation` of the first object of `system` whose `dock_with`
    /// is the player's base, `None` without the system or such an object.
    fn dock_object_reputation(frame: &PanelFrame<'_>, system: u32) -> Option<Vec<u8>> {
        let (data, source) = (frame.data?, frame.source?);
        let system = data.universe.systems.get(&system)?;
        let objects =
            data.universe
                .system_objects(source, system, &data.strings, &mut Reports::default());
        objects
            .into_iter()
            .find(|o| o.dock_with == frame.base_id)
            .map(|o| o.reputation)
    }

    /// The system object that is the docked base among its system's
    /// objects (the system file read through the session's data).
    /// `BuildSystemItems`' reads of `system`: each `[Object]` of its file
    /// whose archetype is a solar (`Archetype::GetSolar`), with the
    /// archetype's object type and radius and the companion's
    /// `shape_name`; `None` without the system, its file or the data.
    fn navmap_system(frame: &PanelFrame<'_>, system: u32) -> Option<navmap::NavMapSystem> {
        let (data, source) = (frame.data?, frame.source?);
        let sys = data.universe.systems.get(&system)?;
        let objects = data
            .universe
            .system_objects(source, sys, &data.strings, &mut Reports::default())
            .into_iter()
            .filter_map(|o| {
                let solar = data.archetypes.solars.get(&o.archetype)?;
                Some(navmap::NavMapObject {
                    id: create_id(&o.nickname),
                    base: o.base,
                    pos: o.pos,
                    archetype: o.archetype,
                    object_type: solar.eq_obj.root.object_type,
                    solar_radius: solar.solar_radius,
                    shape_name: frame.cli.map_or_else(
                        || crate::cli_arch::DEFAULT_SOLAR_SHAPE.to_vec(),
                        |c| c.solar_shape(o.archetype).to_vec(),
                    ),
                    ids_name: o.ids_name,
                    ids_info: o.ids_info,
                    visit: o.visit,
                    goto: o.goto,
                    next_ring: o.next_ring.clone(),
                    prev_ring: o.prev_ring.clone(),
                    nickname: o.nickname,
                })
            })
            .collect();
        Some(navmap::NavMapSystem {
            system,
            nav_map_scale: sys.nav_map_scale,
            objects,
        })
    }

    /// `BuildUniverseItems`' and `BuildJumpLinks`' reads of each system,
    /// in id order (`GetFirstSystem` / `GetNextSystem`).
    fn navmap_universe(data: &GameData) -> navmap::NavMapUniverse {
        navmap::NavMapUniverse {
            systems: data
                .universe
                .systems
                .iter()
                .map(|(&id, s)| navmap::NavMapUniverseSystem {
                    id,
                    pos: [s.pos.x, s.pos.y],
                    visit: s.visit,
                    ids_info: s.ids_info,
                    strid_name: s.strid_name,
                    hidden: navmap::HIDDEN_SYSTEMS.iter().any(|n| create_id(n) == id),
                    connections: s
                        .connections
                        .iter()
                        .map(|c| (c.goto_system, c.object_id, c.visit))
                        .collect(),
                })
                .collect(),
        }
    }

    /// `CachedBasePosition(base, system)` (`nn_navmap_update.cpp:249`):
    /// the position of the system's object that docks with the base, else
    /// a mission-created solar's of the base, else zero.
    /// A record of the server's group positions as the map keeps it
    /// (`NavMapSetGroupPositions`): a docked member is at its base. Its name
    /// is the one the map's hover asks for.
    fn group_member(
        &mut self,
        frame: &PanelFrame<'_>,
        record: &navmap::GroupPosition,
    ) -> Option<navmap::GroupMember> {
        let position = if record.base == 0 {
            record.position
        } else {
            let at = self.cached_base_position(frame, record.base, record.system);
            [at.x, at.y, at.z]
        };
        if !navmap::group_place_kept(position) {
            return None;
        }
        let name = frame.vibes.and_then(|(vibes, _)| {
            let (result, group) = vibes.affiliation(record.vibe, false);
            (result != 0 || group == game_sim::data::vibe::NO_AFFILIATION)
                .then(|| vibes.name(record.vibe).map(|n| n.2))
                .flatten()
        });
        Some(navmap::GroupMember {
            position,
            system: record.system,
            vibe: record.vibe,
            name,
        })
    }

    fn cached_base_position(
        &mut self,
        frame: &PanelFrame<'_>,
        base: u32,
        system: u32,
    ) -> neuron_core::math::Vector {
        let key = (frame.server, system, base);
        if let Some(&pos) = self.base_places.get(&key) {
            return pos;
        }
        let found = frame.data.zip(frame.source).and_then(|(data, source)| {
            let sys = data.universe.systems.get(&system)?;
            data.universe
                .system_objects(source, sys, &data.strings, &mut Reports::default())
                .into_iter()
                .find(|o| o.dock_with == base)
                .map(|o| o.pos)
        });
        let pos = found
            .or_else(|| {
                let source = frame.source?;
                let solars = self.mission_solars.get_or_insert_with(|| {
                    source
                        .read(MISSION_CREATED_SOLARS_INI)
                        .map(|t| help::load_mission_created_solars(&t))
                        .unwrap_or_default()
                });
                solars.iter().find(|s| s.base_id == base).map(|s| s.pos)
            })
            .unwrap_or(neuron_core::math::Vector::ZERO);
        self.base_places.insert(key, pos);
        pos
    }

    /// `ResolveBestPathWaypoint`'s token walk (`nn_navmap_update.cpp:871`):
    /// a navigation marker's system and position, or the object docking
    /// with a base token's base, searched in the system token's system when
    /// one came first, else in the base's own system and then the others.
    /// `BestPathWaypointSystem` (`nn_navmap_panels.cpp`): the first of the
    /// record's tokens that names a system: a base's (the system one of
    /// whose objects docks with it), a nav marker's first word, a system's
    /// id; 0 for none.
    fn route_system(
        &mut self,
        frame: &PanelFrame<'_>,
        record: &crate::best_path::BestPathWaypoint,
    ) -> u32 {
        use game_sim::protocol::fmtstr::{FmtValue, TAG_BASE, TAG_SYSTEM};
        for value in &record.marker.values {
            match value {
                FmtValue::Value { tag, value, .. } if *tag == TAG_BASE => {
                    let key = (frame.server, None, *value);
                    let answer = if let Some(&answer) = self.token_places.get(&key) {
                        answer
                    } else {
                        let answer = Self::find_docking(frame, None, *value);
                        self.token_places.insert(key, answer);
                        answer
                    };
                    return answer.map_or(0, |(_, system)| system);
                }
                FmtValue::NavMarker { data, .. } => return data[0],
                FmtValue::Value { tag, value, .. } if *tag == TAG_SYSTEM => return *value,
                _ => {}
            }
        }
        0
    }

    fn resolve_tokens(
        &mut self,
        frame: &PanelFrame<'_>,
        record: &crate::best_path::BestPathWaypoint,
    ) -> Option<(neuron_core::math::Vector, u32)> {
        use game_sim::protocol::fmtstr::{FmtValue, TAG_BASE, TAG_SYSTEM};
        let mut known = None;
        for value in &record.marker.values {
            match value {
                FmtValue::Value { tag, value, .. } if *tag == TAG_SYSTEM => known = Some(*value),
                FmtValue::NavMarker { data, .. } => {
                    return Some((
                        neuron_core::math::Vector::new(
                            f32::from_bits(data[2]),
                            f32::from_bits(data[3]),
                            f32::from_bits(data[4]),
                        ),
                        data[0],
                    ));
                }
                FmtValue::Value { tag, value, .. } if *tag == TAG_BASE => {
                    let key = (frame.server, known, *value);
                    if let Some(&answer) = self.token_places.get(&key) {
                        return answer;
                    }
                    let answer = Self::find_docking(frame, known, *value);
                    self.token_places.insert(key, answer);
                    return answer;
                }
                _ => {}
            }
        }
        None
    }

    /// The first system object docking with `base`: in `system` alone when
    /// given, else in the base's system and then every other.
    fn find_docking(
        frame: &PanelFrame<'_>,
        system: Option<u32>,
        base: u32,
    ) -> Option<(neuron_core::math::Vector, u32)> {
        let (data, source) = (frame.data?, frame.source?);
        let universe = &data.universe;
        let order: Vec<u32> = match system {
            Some(s) => vec![s],
            None => {
                let first = universe.bases.get(&base).map(|b| b.system);
                first
                    .into_iter()
                    .chain(
                        universe
                            .systems
                            .keys()
                            .copied()
                            .filter(|&s| Some(s) != first),
                    )
                    .collect()
            }
        };
        order.into_iter().find_map(|id| {
            let sys = universe.systems.get(&id)?;
            universe
                .system_objects(source, sys, &data.strings, &mut Reports::default())
                .into_iter()
                .find(|o| o.dock_with == base)
                .map(|o| (o.pos, id))
        })
    }

    fn base_object(&mut self, frame: &PanelFrame<'_>, system: u32) -> Option<(i32, u8, u32)> {
        let (data, source) = (frame.data?, frame.source?);
        let system = data.universe.systems.get(&system)?;
        let objects =
            data.universe
                .system_objects(source, system, &data.strings, &mut Reports::default());
        let found = help::base_object(&objects, frame.base_id)
            .map(|o| (o.ids_info, o.visit, create_id(&o.nickname)));
        if found.is_some_and(|(ids_info, _, _)| ids_info != 0) {
            return found;
        }
        // A mission-created base's `ids_info`, with the visit bits the
        // passes left (none without a match); nothing without one.
        let solars = self.mission_solars.get_or_insert_with(|| {
            source
                .read(MISSION_CREATED_SOLARS_INI)
                .map(|t| help::load_mission_created_solars(&t))
                .unwrap_or_default()
        });
        match solars.iter().find(|s| s.base_id == frame.base_id) {
            Some(solar) => {
                let (_, visit, nickname) = found.unwrap_or((0, 0, 0));
                Some((solar.ids_info, visit, nickname))
            }
            None => found,
        }
    }
}

#[cfg(test)]
mod tests;

/// `NavMapZoneAt(system, pos, 1, 0, 0)` (`nn_navmap_update.cpp:636`): of
/// the zones the system's zone tree finds for a 0.1 sphere at `pos`, the
/// named ones the player knows (the visit map's flags of the zone OR its
/// own visit byte, bit 0) holding `pos` across x and z, the one of the
/// smallest radius (a strictly smaller one wins): its name's and its
/// info's ids.
fn zone_at(
    data: &game_sim::data::config::GameData,
    system: u32,
    pos: neuron_core::math::Vector,
    visit: &dyn Fn(u32) -> u8,
) -> Option<(i32, i32)> {
    let sphere = game_sim::data::zone::query::Sphere {
        center: pos,
        radius: 0.1,
    };
    let found = data.universe.zones_found(system, |tree, found| {
        tree.query_sphere(&sphere, found);
    });
    let mut best: Option<(i32, i32)> = None;
    let mut best_radius = 1.0e20_f32;
    for zone in found {
        if zone.ids_name == 0 {
            continue;
        }
        if (visit(zone.nickname) | zone.visit) & 1 == 0 {
            continue;
        }
        if !zone.in_zone_xz(pos, 0.0) {
            continue;
        }
        let radius = zone.radius();
        if radius < best_radius {
            best_radius = radius;
            best = Some((zone.ids_name, zone.ids_info));
        }
    }
    best
}

/// `EquipDescList::get_cargo_space_occupied` over the player's records:
/// each cargo-bay line's count times its archetype's volume (0 for an
/// unknown one, D116), added to a float total stored after each line.
fn cargo_space_occupied(
    data: &game_sim::data::config::GameData,
    records: &[game_sim::protocol::records::EquipRecord],
) -> f32 {
    let mut total = 0.0f32;
    for r in records {
        if !r.hardpoint.is_empty() || r.arch_id == 0 {
            continue;
        }
        let volume = data
            .archetypes
            .equipment
            .get(&r.arch_id)
            .map_or(0.0, |e| e.volume);
        #[allow(clippy::cast_possible_truncation)]
        {
            total = (f64::from(r.count) * f64::from(volume) + f64::from(total)) as f32;
        }
    }
    total
}

/// Of each archetype in `records`, the count of the item
/// `find_matching_cargo(arch, 0, 1.0f)` finds: a combinable good's first
/// item, a mission's left out; otherwise the unmounted item whose
/// health is closest to 1 (the first of equal ones; the difference is
/// compared unrounded with the best so far, which starts at 2 and is
/// stored as a float).
fn carried_counts(
    data: &game_sim::data::config::GameData,
    records: &[game_sim::protocol::records::EquipRecord],
) -> std::collections::BTreeMap<u32, i32> {
    use crate::receiver::player_equipment::is_mission;
    let mut out = std::collections::BTreeMap::new();
    for arch in records.iter().map(|r| r.arch_id) {
        if out.contains_key(&arch) {
            continue;
        }
        let found = if data.goods.arch_is_combinable(arch) {
            records
                .iter()
                .find(|r| r.arch_id == arch && !is_mission(r) && r.count >= 0)
        } else {
            let mut best = None;
            let mut best_diff = 2.0f32;
            for r in records {
                if r.arch_id != arch || is_mission(r) || r.equipped != 0 {
                    continue;
                }
                let diff = 1.0 - f64::from(r.health);
                if diff < f64::from(best_diff) {
                    #[allow(clippy::cast_possible_truncation)]
                    {
                        best_diff = diff as f32;
                    }
                    best = Some(r);
                }
            }
            best
        };
        if let Some(r) = found {
            out.insert(arch, r.count);
        }
    }
    out
}

/// A launcher's projectile (`ProjectileArchetype` of a gun, mine dropper or
/// countermeasure dropper), when it names one.
fn launcher_ammo(data: &game_sim::data::config::GameData, arch_id: u32) -> Option<u32> {
    use game_sim::data::archetype::equipment::EquipmentKind;
    let projectile = match &data.archetypes.equipment.get(&arch_id)?.kind {
        EquipmentKind::Gun(g) => g.launcher.projectile_archetype,
        EquipmentKind::MineDropper(l) => l.projectile_archetype,
        EquipmentKind::CounterMeasureDropper { launcher, .. } => launcher.projectile_archetype,
        _ => return None,
    };
    (projectile != 0).then_some(projectile)
}

/// The player's list as the inventory's rows read it: each record's
/// archetype view, count, health and equipped byte and mission flag, and
/// whether a launcher of the list fires it (`NnListHasLauncherFor`: the
/// launcher's projectile resolves to an equipment archetype of that id).
/// A good's addon list (`GoodInfo::AddonLow`, the ship package's items)
/// as a window's rows, as [`loadout_rows`] makes the player's list's: each
/// item with its archetype's view, its count, health and equipped bit, its
/// hardpoint (none in the cargo bay) and its launcher tests.
pub(crate) fn addon_rows(
    data: &game_sim::data::config::GameData,
    addons: &[game_sim::data::equip_desc::EquipDesc],
    market: Option<&crate::base::market::ClientMarket>,
) -> Vec<super::inventory::LoadoutRow> {
    let fired: Vec<u32> = addons
        .iter()
        .filter_map(|a| launcher_ammo(data, a.arch_id))
        .filter(|ammo| data.archetypes.equipment.contains_key(ammo))
        .collect();
    addons
        .iter()
        .map(|a| super::inventory::LoadoutRow {
            id: a.id,
            view: super::market::item_view(data, a.arch_id, market),
            count: a.count,
            health: a.health,
            equipped: a.equipped != 0,
            mission: a.mission,
            has_launcher: fired.contains(&a.arch_id),
            ammo: launcher_ammo(data, a.arch_id),
            hardpoint: crate::base::equip_visuals::LoadoutItem::from_desc(a, data).hardpoint,
            owner: super::inventory::RowOwner::None,
        })
        .collect()
}

fn loadout_rows(
    data: &game_sim::data::config::GameData,
    records: &[game_sim::protocol::records::EquipRecord],
    market: Option<&crate::base::market::ClientMarket>,
) -> Vec<super::inventory::LoadoutRow> {
    let fired: Vec<u32> = records
        .iter()
        .filter_map(|r| launcher_ammo(data, r.arch_id))
        .filter(|ammo| data.archetypes.equipment.contains_key(ammo))
        .collect();
    records
        .iter()
        .map(|r| super::inventory::LoadoutRow {
            id: r.id,
            view: super::market::item_view(data, r.arch_id, market),
            count: r.count,
            health: r.health,
            equipped: r.equipped != 0,
            mission: crate::receiver::player_equipment::is_mission(r),
            has_launcher: fired.contains(&r.arch_id),
            ammo: launcher_ammo(data, r.arch_id),
            hardpoint: crate::base::equip_visuals::LoadoutItem::from_record(r).hardpoint,
            owner: super::inventory::RowOwner::None,
        })
        .collect()
}
