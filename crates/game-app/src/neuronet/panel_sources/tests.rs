use std::collections::BTreeMap;

use game_sim::data::base::{MarketGood, TransactionType};
use game_sim::data::universe::{Base, System};
use game_sim::protocol::fmtstr::FmtStr;
use neuron_core::math::Vector;

use super::*;
use crate::base::market::ClientMarketGood;
use crate::neuronet::help::InfocardMapEntry;

/// The data files of a test, by path.
#[derive(Default)]
struct Files(BTreeMap<Vec<u8>, Vec<u8>>);

impl DataSource for Files {
    fn read(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.0.get(path).cloned()
    }
}

const BASE: &[u8] = b"Li01_01_Base";
const SYSTEM: &[u8] = b"Li01";

/// A universe of one system with one base, whose system file has the
/// base's planet (infocard 0x1234, `visit` 2).
fn world() -> (GameData, Files) {
    let mut data = GameData::default();
    let file = data.strings.alloc(b"li01.ini", false);
    data.universe.directory = b"universe\\".to_vec();
    data.universe.systems.insert(
        create_id(SYSTEM),
        System {
            nickname_id: create_id(SYSTEM),
            nickname: game_sim::data::string_cache::CacheString::EMPTY,
            msg_id_prefix: Vec::new(),
            file,
            strid_name: 0x2001,
            ids_info: 0,
            visit: 0,
            nav_map_scale: 1.0,
            pos: Vector::ZERO,
            connections: Vec::new(),
            zones: Vec::new(),
            space_music: 0,
        },
    );
    data.universe.bases.insert(
        create_id(BASE),
        Base {
            nickname_id: create_id(BASE),
            strid_name: 0x3001,
            system: create_id(SYSTEM),
            ..Base::default()
        },
    );
    data.constants.general.max_player_ammo = 500;
    let mut files = Files::default();
    files.0.insert(
        b"universe\\li01.ini".to_vec(),
        b"[Object]\nnickname = Li01_01\nids_info = 4660\nvisit = 2\nbase = Li01_01_Base\n".to_vec(),
    );
    files.0.insert(
        INFOCARD_MAP_INI.to_vec(),
        b"[InfocardMapTable]\nmap = 4660, 4661, 1, 1, 1\n".to_vec(),
    );
    (data, files)
}

/// A market of one stocked good.
fn market() -> ClientMarket {
    let mut market = ClientMarket::new();
    market.insert(
        7,
        ClientMarketGood {
            info: MarketGood {
                good_id: 7,
                price: 10.0,
                min_inventory: 1,
                max_inventory: 5,
                transaction: TransactionType::BUY_AND_SELL,
                min_level: 0.0,
                min_rep: 0.0,
            },
            stock: 0x7F00_0000,
            price_scale: 1.0,
        },
    );
    market
}

/// The player: 500 credits, a ship, the planet visited (flags 4) and a
/// mission log of one record.
fn player() -> PlayerState {
    let mut player = PlayerState {
        credits: 500,
        ship_arch: 0xabcd,
        ..PlayerState::default()
    };
    player.visited.insert(create_id(b"Li01_01"), 4);
    player
}

fn docked<'a>(
    data: &'a GameData,
    files: &'a Files,
    player: &'a PlayerState,
    market: &'a ClientMarket,
    loads: u32,
) -> PanelFrame<'a> {
    PanelFrame {
        data: Some(data),
        source: Some(files),
        cli: None,
        server: 1,
        player: Some(player),
        story_star: None,
        base_id: create_id(BASE),
        base_loads: loads,
        market: Some(market),
        space_system: 0,
        player_position: None,
        ship_model: None,
        single_player: true,
        vibes: None,
        player_vibe: -1,
        player_base: 0,
        player_pose: None,
        route_positions: &[],
    }
}

#[test]
fn docked_the_panels_get_the_market_the_money_the_ship_and_the_base() {
    let (data, files) = world();
    let (player, market) = (player(), market());
    let mut sources = PanelSources::default();
    sources.load_infocard_map(Some(&files));
    let mut inputs = PanelInputs::default();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);

    let inventory = &inputs.inventory;
    let view = inventory.market.as_ref().expect("the base's market");
    assert_eq!(view.market, market);
    assert_eq!(inventory.credits, 500);
    assert_eq!(inventory.ship_arch_id, 0xabcd);
    assert_eq!(inventory.base_name_ids, 0x3001);
    assert_eq!(inventory.max_player_ammo, 500);
    assert!(inventory.single_player);
    // No rank answer yet: `G_PlayerRankLevel`'s 0. No object docks with
    // the base: a feeling of 1. The last filter is not sourced (D1260).
    assert_eq!((inventory.rank_level, inventory.last_mode), (0, 0));
    assert_eq!(inventory.base_feeling.to_bits(), 1.0f32.to_bits());

    let help = &inputs.help;
    assert!(help.docked);
    assert_eq!((help.system_name_ids, help.base_name_ids), (0x2001, 0x3001));
    assert_eq!(help.base_ids_info, 0x1234);
    // The object's `visit` OR the visit map's flags of its nickname.
    assert_eq!(help.visit_flags, 2 | 4);
    assert_eq!(
        help.infocard,
        Some(InfocardMapEntry {
            extra_ids: 0x1235,
            equipment: 1,
            commodities: 1,
            ships: 1,
        })
    );

    assert_eq!(inputs.navmap.player_system, create_id(SYSTEM));
    assert_eq!(inputs.navmap.player_system_name_ids, 0x2001);
    assert!(!inputs.navmap.player_system_hidden);
    assert_eq!(inputs.player_info.visit_flags, player.visited);
    assert_eq!(inputs.player_info.affiliation, u32::MAX);
}

#[test]
fn the_market_view_is_built_once_per_base_load() {
    let (data, files) = world();
    let (player, market) = (player(), market());
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    let first = inputs.inventory.market.clone().unwrap();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert!(Rc::ptr_eq(
        &first,
        inputs.inventory.market.as_ref().unwrap()
    ));
    // The base loaded again: its market was filled again.
    sources.fill(&docked(&data, &files, &player, &market, 2), &mut inputs);
    assert!(!Rc::ptr_eq(
        &first,
        inputs.inventory.market.as_ref().unwrap()
    ));
}

#[test]
fn in_space_the_panels_have_no_base() {
    let (data, files) = world();
    let (player, market) = (player(), market());
    let mut sources = PanelSources::default();
    sources.load_infocard_map(Some(&files));
    let mut inputs = PanelInputs::default();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    let space = PanelFrame {
        base_id: 0,
        market: None,
        space_system: create_id(SYSTEM),
        ..docked(&data, &files, &player, &market, 1)
    };
    sources.fill(&space, &mut inputs);
    assert!(inputs.inventory.market.is_none());
    assert_eq!(inputs.inventory.base_name_ids, 0);
    assert_eq!(inputs.inventory.credits, 500);
    let help = &inputs.help;
    assert!(!help.docked);
    assert_eq!((help.base_ids_info, help.visit_flags), (0, 0));
    assert!(help.infocard.is_none());
    assert_eq!(help.system_name_ids, 0x2001);
    assert_eq!(inputs.navmap.player_system, create_id(SYSTEM));
}

#[test]
fn the_history_follows_the_mission_log() {
    let (data, files) = world();
    let (mut player, market) = (player(), market());
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert!(inputs.story_star.history.is_empty());
    // A block of one record: type 0, count 1, one empty format string.
    let record = FmtStr::default().flatten().expect("a flat string");
    let mut block = vec![0, 0, 0, 0, 1, 0, 0, 0];
    block.extend_from_slice(&record);
    player.mission_log = block.clone();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert_eq!(inputs.story_star.history, story_star::load_history(&block));
    assert_eq!(inputs.story_star.history.len(), 1);
    assert!(inputs.story_star.single_player);
}

#[test]
fn the_infocard_map_lives_with_the_neuronet_system() {
    let (_, files) = world();
    let mut sources = PanelSources::default();
    sources.load_infocard_map(Some(&files));
    assert_eq!(sources.infocard_map.as_ref().map(|m| m.len()), Some(1));
    // Loaded once: a second create keeps it.
    sources.load_infocard_map(None);
    assert_eq!(sources.infocard_map.as_ref().map(|m| m.len()), Some(1));
    sources.free_infocard_map();
    assert!(sources.infocard_map.is_none());
    sources.load_infocard_map(None);
    assert_eq!(sources.infocard_map, Some(Rc::new(BTreeMap::new())));
}

#[test]
fn without_a_session_or_a_link_the_inputs_are_empty() {
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    sources.fill(
        &PanelFrame {
            data: None,
            source: None,
            cli: None,
            server: 0,
            player: None,
            story_star: None,
            base_id: 0,
            base_loads: 0,
            market: None,
            space_system: 0,
            player_position: None,
            ship_model: None,
            single_player: true,
            vibes: None,
            player_vibe: -1,
            player_base: 0,
            player_pose: None,
            route_positions: &[],
        },
        &mut inputs,
    );
    assert!(inputs.inventory.market.is_none());
    assert_eq!(inputs.inventory.credits, 0);
    assert!(inputs.player_info.visit_flags.is_empty());
    assert!(inputs.player_info.ship_types.is_empty());
}

#[test]
fn the_navigation_map_gets_the_players_waypoints_and_the_first_route() {
    let (data, files) = world();
    let (mut player, market) = (player(), market());
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert!(inputs.navmap.waypoints.is_empty() && inputs.navmap.route.is_none());
    let system = inputs.navmap.player_system;

    let pos = neuron_core::math::Vector::new(1.0, 2.0, 3.0);
    assert!(player.waypoints.add(pos, system, 0));
    assert!(player.waypoints.add(pos, 0x1234_5678, 0));
    let route = |mad_lib| crate::best_path::BestPath {
        text: game_sim::protocol::fmtstr::FmtStr::new(mad_lib),
        field_50: 3,
        ..crate::best_path::BestPath::default()
    };
    player.best_paths.paths.insert(9, route(20));
    player.best_paths.paths.insert(4, route(10));
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);

    let w = &inputs.navmap.waypoints;
    assert_eq!(w.len(), 2);
    assert_eq!((w[0].auto_id, w[0].position), (1, pos));
    assert_eq!(
        w[0].system_name_ids,
        Some(inputs.navmap.player_system_name_ids)
    );
    assert_eq!((w[1].auto_id, w[1].system_name_ids), (2, None));
    // `BestPathGetFirst`: the smallest key's route.
    assert_eq!(inputs.navmap.route, Some(route(10)));
}

#[test]
fn the_rank_level_is_the_receivers() {
    let (data, files) = world();
    let (mut player, market) = (player(), market());
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    player.rank_level = -1;
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert_eq!(inputs.inventory.rank_level, -1);
    player.rank_level = 4;
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert_eq!(inputs.inventory.rank_level, 4);
}

/// `GetBaseFactionFeeling`: the object that docks with the base (not the
/// one that is the base) gives the group; the player's vibe's feeling
/// towards it is the store's, read again each frame; without the player's
/// record, or without a docking object, 1.
#[test]
fn the_base_feeling_is_the_players_vibes_towards_the_docking_objects_group() {
    use game_sim::data::reputation::Relation;
    use game_sim::data::vibe::{VibeDb, VibeMode};

    let (data, mut files) = world();
    files.0.insert(
        b"universe\\li01.ini".to_vec(),
        b"[Object]\nnickname = Li01_01\nids_info = 4660\nbase = Li01_01_Base\nreputation = li_p_grp\n\
[Object]\nnickname = Li01_01_dock\ndock_with = Li01_01_Base\nreputation = li_n_grp_and_more\n"
            .to_vec(),
    );
    let mut reputation = Reputation::default();
    // `TString<16>` cuts the object's name to the group's.
    let group = game_sim::data::reputation::group_id(b"li_n_grp_and_mor");
    reputation.set(b"li_n_grp_and_mor", &[]);
    reputation.set(
        b"li_p_grp",
        &[Relation {
            group_id: group,
            feeling: 0.5,
        }],
    );
    let mut vibes = Vibes::new(VibeDb::default(), VibeMode::SinglePlayer);
    assert_eq!(vibes.alloc(1), 0);
    assert_eq!(vibes.set_client_id(1, 1), 0);
    assert_eq!(
        vibes.set_group_feelings_towards(1, group, -0.25, &reputation),
        0
    );
    let expected = vibes.group_feelings_towards(1, group, &reputation);
    assert_eq!(expected.0, 0);
    assert_eq!(expected.1.to_bits(), (-0.25f32).to_bits());

    let (player, market) = (player(), market());
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    let frame = PanelFrame {
        vibes: Some((&vibes, &reputation)),
        player_vibe: 1,
        ..docked(&data, &files, &player, &market, 1)
    };
    sources.fill(&frame, &mut inputs);
    assert_eq!(
        inputs.inventory.base_feeling.to_bits(),
        (-0.25f32).to_bits()
    );

    // No record of the player's vibe (-2): 1.
    let unknown = PanelFrame {
        player_vibe: 2,
        ..frame
    };
    sources.fill(&unknown, &mut inputs);
    assert_eq!(inputs.inventory.base_feeling.to_bits(), 1.0f32.to_bits());

    // The store changed: read again.
    let mut vibes2 = vibes.clone();
    assert_eq!(
        vibes2.set_group_feelings_towards(1, group, 0.75, &reputation),
        0
    );
    let changed = PanelFrame {
        vibes: Some((&vibes2, &reputation)),
        ..frame
    };
    sources.fill(&changed, &mut inputs);
    assert_eq!(
        inputs.inventory.base_feeling.to_bits(),
        vibes2
            .group_feelings_towards(1, group, &reputation)
            .1
            .to_bits()
    );

    // Without an object that docks with the base: 1.
    let (data, files) = world();
    let mut sources = PanelSources::default();
    let frame = PanelFrame {
        vibes: Some((&vibes, &reputation)),
        player_vibe: 1,
        ..docked(&data, &files, &player, &market, 1)
    };
    sources.fill(&frame, &mut inputs);
    assert_eq!(inputs.inventory.base_feeling.to_bits(), 1.0f32.to_bits());
}

/// In space the help gets the player's position, the system's map scale
/// and the zone `NavMapZoneAt` picks: of the named zones the player knows
/// holding the position, the smallest.
#[test]
fn in_space_the_help_gets_the_smallest_known_named_zone_holding_the_ship() {
    use game_sim::data::zone::{Zone, ZoneShape};
    let (mut data, files) = world();
    let system = create_id(SYSTEM);
    // (nickname, radius, ids_name, visit)
    let zones: [(&[u8], f32, i32, u8); 4] = [
        (b"Zone_Big", 1000.0, 50, 1),
        (b"Zone_Unknown", 500.0, 60, 0),
        (b"Zone_Unnamed", 300.0, 0, 1),
        (b"Zone_Away", 200.0, 70, 1),
    ];
    for (nickname, radius, ids_name, visit) in zones {
        let mut zone = Zone::new(system);
        zone.nickname = create_id(nickname);
        zone.shape = ZoneShape::Sphere;
        zone.size = Vector {
            x: radius,
            y: radius,
            z: radius,
        };
        if nickname == b"Zone_Away" {
            zone.pos.x = 5000.0;
        }
        zone.ids_name = ids_name;
        zone.ids_info = ids_name + 1;
        zone.visit = visit;
        data.universe.zones.insert(zone.nickname, zone);
        data.universe
            .systems
            .get_mut(&system)
            .unwrap()
            .zones
            .push(create_id(nickname));
    }
    data.universe
        .systems
        .get_mut(&system)
        .unwrap()
        .nav_map_scale = 0.5;
    let (mut player, market) = (player(), market());
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    let position = Vector {
        x: 10.0,
        y: 0.0,
        z: -10.0,
    };
    let fill = |sources: &mut PanelSources, inputs: &mut PanelInputs, player: &PlayerState| {
        sources.fill(
            &PanelFrame {
                base_id: 0,
                market: None,
                space_system: system,
                player_position: Some(position),
                ..docked(&data, &files, player, &market, 1)
            },
            inputs,
        );
    };
    fill(&mut sources, &mut inputs, &player);
    assert_eq!(inputs.help.player_position, Some(position));
    assert_eq!(inputs.help.nav_map_scale, Some(0.5));
    assert_eq!(inputs.help.zone, Some((50, 51)));
    // The visit map makes the smaller zone known.
    player.visited.insert(create_id(b"Zone_Unknown"), 1);
    fill(&mut sources, &mut inputs, &player);
    assert_eq!(inputs.help.zone, Some((60, 61)));
    // Docked there is no position and no zone.
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert_eq!(
        (inputs.help.player_position, inputs.help.zone),
        (None, None)
    );
}

/// Docked at a base whose system has no object for it, the help takes a
/// mission-created base's infocard (`LoadMissionCreatedSolars`), with no
/// visit bits; a base with neither has none.
#[test]
fn a_mission_created_base_gives_the_help_its_infocard() {
    let (mut data, mut files) = world();
    let other = create_id(b"Li01_99_Base");
    data.universe.bases.insert(
        other,
        Base {
            nickname_id: other,
            strid_name: 0x3002,
            system: create_id(SYSTEM),
            ..Base::default()
        },
    );
    files.0.insert(
        MISSION_CREATED_SOLARS_INI.to_vec(),
        b"[MissionCreatedSolar]\nbase = Li01_99_Base\npos = 0, 0, 0\nids_info = 5000\n".to_vec(),
    );
    let (player, market) = (player(), market());
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    let frame = |base: u32| PanelFrame {
        base_id: base,
        ..docked(&data, &files, &player, &market, 1)
    };
    sources.fill(&frame(other), &mut inputs);
    assert_eq!(inputs.help.base_ids_info, 5000);
    assert_eq!(inputs.help.visit_flags, 0);
    // The system object's infocard comes first.
    sources.fill(&frame(create_id(BASE)), &mut inputs);
    assert_eq!(inputs.help.base_ids_info, 4660);
    let none = create_id(b"Li01_98_Base");
    sources.fill(&frame(none), &mut inputs);
    assert_eq!(inputs.help.base_ids_info, 0);
}

/// The navigation map's system view: the player's system's objects with
/// a solar archetype, each with the archetype's type and radius and the
/// companion's `shape_name`, read once per system; the visit-map flags of
/// each every frame.
#[test]
fn the_navmap_reads_the_systems_solar_objects() {
    let (mut data, mut files) = world();
    let mut planet = game_sim::data::archetype::eq_obj::Solar::default();
    planet.eq_obj.root.object_type = 2;
    planet.solar_radius = 1500.0;
    data.archetypes
        .solars
        .insert(create_id(b"planet_a"), planet);
    files.0.insert(
        b"universe\\li01.ini".to_vec(),
        b"[Object]\nnickname = Li01_01\nids_info = 4660\nvisit = 2\nbase = Li01_01_Base\n\
          [Object]\nnickname = Li01_planet\narchetype = planet_a\npos = 100, 0, -200\nids_name = 77\nvisit = 1\n"
            .to_vec(),
    );
    let mut cli = crate::cli_arch::CliArchDb::default();
    let mut reader = neuron_core::ini::IniReader::new();
    assert!(reader.open_memory(b"[Solar]\nnickname = planet_a\nshape_name = NAV_planet\n"));
    cli.read_solars(&mut reader);
    let (mut player, market) = (player(), market());
    player.visited.insert(create_id(b"Li01_planet"), 4);
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    sources.fill(
        &PanelFrame {
            cli: Some(&cli),
            ..docked(&data, &files, &player, &market, 1)
        },
        &mut inputs,
    );
    let system = inputs.navmap.system.clone().expect("the player's system");
    assert_eq!(system.system, create_id(SYSTEM));
    assert_eq!(system.nav_map_scale, 1.0);
    let [object] = &system.objects[..] else {
        panic!("one solar object: {:?}", system.objects);
    };
    assert_eq!(object.id, create_id(b"Li01_planet"));
    assert_eq!((object.object_type, object.solar_radius), (2, 1500.0));
    assert_eq!(object.shape_name, b"NAV_planet");
    assert_eq!((object.ids_name, object.visit), (77, 1));
    assert_eq!(object.pos, Vector::new(100.0, 0.0, -200.0));
    assert_eq!(inputs.navmap.object_visits, [4]);
    // Read once: the same system keeps its objects.
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert!(std::rc::Rc::ptr_eq(
        inputs.navmap.system.as_ref().unwrap(),
        &system
    ));
}

/// A focus request (`G_NavMapRequestedSystem`) gives the map the requested
/// system with its name and the objects of that system; once the map shows
/// a system its objects stay those of the shown one, and with no map back
/// to the player's.
#[test]
fn a_focus_request_gives_the_map_the_requested_systems_objects() {
    let (mut data, mut files) = world();
    let other = create_id(b"li02");
    let file = data.strings.alloc(b"li02.ini", false);
    data.universe.systems.insert(
        other,
        System {
            nickname_id: other,
            file,
            strid_name: 0x2002,
            ..data.universe.systems[&create_id(SYSTEM)].clone()
        },
    );
    let mut planet = game_sim::data::archetype::eq_obj::Solar::default();
    planet.eq_obj.root.object_type = 2;
    data.archetypes
        .solars
        .insert(create_id(b"planet_a"), planet);
    files.0.insert(
        b"universe\\li02.ini".to_vec(),
        b"[Object]\nnickname = Li02_planet\narchetype = planet_a\n".to_vec(),
    );
    let (player, market) = (player(), market());
    let mut sources = PanelSources {
        navmap_request: Some(other),
        navmap_request_pos: Some([1.0, 2.0, 3.0]),
        ..PanelSources::default()
    };
    let mut inputs = PanelInputs::default();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert_eq!(
        inputs.navmap.requested,
        Some((
            other,
            navmap::NavMapSystemInfo {
                name_ids: 0x2002,
                hidden: false,
            }
        ))
    );
    assert_eq!(inputs.navmap.requested_pos, Some([1.0, 2.0, 3.0]));
    let system = inputs.navmap.system.clone().expect("the requested system");
    assert_eq!(system.system, other);
    assert_eq!(system.objects[0].id, create_id(b"Li02_planet"));
    // The map showed it: the request is gone, the objects stay.
    sources.navmap_request = None;
    sources.navmap_shown = Some(other);
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert_eq!(inputs.navmap.requested, None);
    assert_eq!(inputs.navmap.requested_pos, None);
    assert_eq!(inputs.navmap.system.as_ref().unwrap().system, other);
    // The map closed: the player's system again.
    sources.navmap_shown = None;
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    assert_eq!(
        inputs.navmap.system.as_ref().unwrap().system,
        create_id(SYSTEM)
    );
}

/// The map's universe: every system in id order with its position, names
/// and connections, and the visit map's flags of each system and then of
/// each connection's object.
#[test]
fn the_map_reads_the_universes_systems_and_their_visits() {
    use game_sim::data::universe::Connection;
    let (mut data, files) = world();
    let home = create_id(SYSTEM);
    let gate = create_id(b"li01_to_li02");
    data.universe
        .systems
        .get_mut(&home)
        .unwrap()
        .connections
        .push(Connection {
            goto_system: 7,
            object: gate,
            object_id: gate,
            pos: Vector::default(),
            visit: 0,
            gate_type: Default::default(),
        });
    data.universe.systems.get_mut(&home).unwrap().pos = Vector::new(3.0, 4.0, 0.0);
    let (mut player, market) = (player(), market());
    player.visited.insert(home, 1);
    player.visited.insert(gate, 1);
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    sources.fill(&docked(&data, &files, &player, &market, 1), &mut inputs);
    let universe = inputs.navmap.universe.clone().expect("the universe");
    let ids: Vec<u32> = universe.systems.iter().map(|s| s.id).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "in id order");
    let system = universe.system(home).unwrap();
    assert_eq!(system.pos, [3.0, 4.0]);
    assert_eq!(system.connections, [(7, gate, 0)]);
    let index = ids.iter().position(|&id| id == home).unwrap();
    assert_eq!(inputs.navmap.universe_visits[index], 1);
    assert_eq!(*inputs.navmap.universe_visits.last().unwrap(), 1);
    assert_eq!(inputs.navmap.universe_visits.len(), ids.len() + 1);
}

/// A ship package's addons as rows: the count, health and equipped bit as
/// the list gives them, an internal item in the cargo bay (no hardpoint)
/// and a mounted one on its hardpoint.
#[test]
fn a_packages_addons_become_rows() {
    use game_sim::data::equip_desc::EquipDesc;
    let mut data = GameData::default();
    let hardpoint = data.strings.alloc(b"HpWeapon01", false);
    let mut gun = EquipDesc::new(&data.strings);
    gun.arch_id = 30;
    gun.count = 1;
    gun.health = 1.0;
    gun.equipped = 1;
    gun.hardpoint = hardpoint;
    let mut bay = EquipDesc::new(&data.strings);
    bay.arch_id = 31;
    bay.count = 4;
    bay.health = 1.0;
    bay.equipped = 1;
    bay.make_internal(&data.strings);
    let rows = super::addon_rows(&data, &[gun, bay], None);
    let got: Vec<(u32, i32, bool, Option<Vec<u8>>)> = rows
        .iter()
        .map(|r| (r.view.arch_id, r.count, r.equipped, r.hardpoint.clone()))
        .collect();
    assert_eq!(
        got,
        [
            (30, 1, true, Some(b"HpWeapon01".to_vec())),
            (31, 4, true, None)
        ]
    );
}

/// The navigation map's player place and route records: docked, the base's
/// position is its docking object's (`CachedBasePosition`); a record the
/// client did not resolve takes its token walk's answer (the object
/// docking with a base token's base, in its system); in space the ship's
/// pose is kept as the last one.
#[test]
fn the_navmap_places_the_player_and_the_route_records() {
    let (data, mut files) = world();
    files.0.insert(
        b"universe\\li01.ini".to_vec(),
        b"[Object]\nnickname = Li01_01_dock\npos = 10, 20, 30\ndock_with = Li01_01_Base\n".to_vec(),
    );
    let (mut player, market) = (player(), market());
    let mut base_record = game_sim::protocol::fmtstr::FmtStr::new(1);
    base_record.append_base(create_id(BASE));
    player.best_paths.paths.insert(
        1,
        crate::best_path::BestPath {
            waypoints: vec![
                crate::best_path::BestPathWaypoint {
                    marker: base_record,
                    state: 0xa,
                },
                crate::best_path::BestPathWaypoint {
                    marker: game_sim::protocol::fmtstr::FmtStr::new(1),
                    state: 0xa,
                },
            ],
            ..crate::best_path::BestPath::default()
        },
    );
    let mut sources = PanelSources::default();
    let mut inputs = PanelInputs::default();
    let answered = [None, Some((Vector::new(7.0, 8.0, 9.0), 5))];
    sources.fill(
        &PanelFrame {
            player_base: create_id(BASE),
            space_system: create_id(SYSTEM),
            route_positions: &answered,
            ..docked(&data, &files, &player, &market, 1)
        },
        &mut inputs,
    );
    let dock = Vector::new(10.0, 20.0, 30.0);
    assert_eq!(inputs.navmap.place.base_position, Some(dock));
    assert_eq!(
        inputs.navmap.route_positions,
        [Some((dock, create_id(SYSTEM))), answered[1]]
    );

    // In space the pose is the last one, and stays when the ship is gone.
    let pose = (
        Vector::new(1.0, 2.0, 3.0),
        neuron_core::math::Matrix::IDENTITY,
    );
    let space = |pose| PanelFrame {
        base_id: 0,
        player_pose: pose,
        ..docked(&data, &files, &player, &market, 1)
    };
    sources.fill(&space(Some(pose)), &mut inputs);
    assert_eq!(inputs.navmap.place.base_position, None);
    sources.fill(&space(None), &mut inputs);
    assert_eq!(inputs.navmap.place.last_position, pose.0);
}

/// `fill_ship_rows`, which the NeuroNet inventory and the cargo scanner
/// share (`NnScanner::Create` runs `NnInventory::Create`): the player's
/// equipment records become the loadout rows in record order, with their
/// ids, counts, equip state and hardpoints, and the ship archetype's hold
/// gives the hold size. Without it the scanner's list had placeholder rows
/// where the C++ lists the player's guns, empty mounts and dropper (port-n1).
#[test]
fn the_ship_rows_come_from_the_players_equipment() {
    use game_sim::protocol::records::EquipRecord;
    let data = GameData::default();
    let record = |id: u16, arch_id: u32, count: i32, hardpoint: &[u8]| EquipRecord {
        count,
        health: 1.0,
        arch_id,
        id,
        equipped: u8::from(!hardpoint.is_empty()),
        field_0f: 0,
        hardpoint: if hardpoint.is_empty() {
            Vec::new()
        } else {
            [hardpoint, b"\0"].concat()
        },
    };
    let records = [
        record(3, 30, 1, b"HpWeapon01"),
        record(4, 30, 1, b"HpWeapon02"),
        record(9, 31, 5, b""),
    ];
    let mut inventory = crate::neuronet::inventory::InventoryInput::default();
    super::fill_ship_rows(&mut inventory, &data, &records, None);
    type Row = (u16, u32, i32, bool, Option<Vec<u8>>);
    let got: Vec<Row> = inventory
        .loadout
        .iter()
        .map(|r| {
            (
                r.id,
                r.view.arch_id,
                r.count,
                r.equipped,
                r.hardpoint.clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (3, 30, 1, true, Some(b"HpWeapon01".to_vec())),
            (4, 30, 1, true, Some(b"HpWeapon02".to_vec())),
            (9, 31, 5, false, None),
        ]
    );
    // No ship archetype in the data: no hold.
    assert_eq!(inventory.hold_size, 0.0);
    assert_eq!(inventory.packed_limits, None);
}
