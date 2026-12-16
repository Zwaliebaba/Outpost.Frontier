use game_sim::protocol::to_client::MissionObjective;

use super::*;

fn objective(state: u8, fmt: &FmtStr) -> MissionObjective {
    MissionObjective {
        state,
        text: fmt.flatten().expect("flattens"),
    }
}

#[test]
fn waypoints_take_the_next_id_and_stop_at_ninety_nine() {
    let mut w = PlayerWaypoints::default();
    assert!(w.add(Vector::new(1.0, 0.0, 0.0), 7, 0));
    assert!(w.add(Vector::new(2.0, 0.0, 0.0), 7, 5));
    assert_eq!((w.count(), w.max_id()), (2, 2));
    w.remove(0);
    assert_eq!(w.get(0).map(|r| (r.auto_id, r.object_id)), Some((2, 5)));
    assert!(w.add(Vector::ZERO, 7, 0));
    assert_eq!(w.get(1).map(|r| r.auto_id), Some(3));
    assert_eq!(w.get(2), None);
    assert_eq!(w.get(-1), None);
    // The largest id reaching 99 refuses more, whatever the count.
    let mut w = PlayerWaypoints::default();
    for _ in 0..MAX_PLAYER_WAYPOINTS {
        assert!(w.add(Vector::ZERO, 1, 0));
    }
    assert!(!w.add(Vector::ZERO, 1, 0));
    assert!(w.reset());
    assert!(!w.reset(), "an empty list is not reset again");
}

#[test]
fn a_requested_route_replaces_the_waypoints_and_tags_its_last() {
    let mut w = PlayerWaypoints {
        tail_tag: 0x99,
        ..PlayerWaypoints::default()
    };
    assert!(w.add(Vector::ZERO, 1, 0));
    let mut data = vec![0u8; 0xc];
    data[4..8].copy_from_slice(&2i32.to_le_bytes());
    data[8] = 1;
    for (x, object, system) in [(10.0f32, 0x11u32, 3u32), (20.0, 0x22, 4)] {
        for f in [x, 0.0, -5.0] {
            data.extend(f.to_le_bytes());
        }
        data.extend(object.to_le_bytes());
        data.extend(system.to_le_bytes());
    }
    assert_eq!(w.apply_best_path_block(&data), (1, true));
    assert_eq!(w.count(), 2);
    let r0 = *w.get(0).unwrap();
    let r1 = *w.get(1).unwrap();
    assert_eq!(
        (r0.pos.x, r0.object_id, r0.system_id, r0.auto_id),
        (10.0, 0x11, 3, 1)
    );
    assert_eq!(
        (r1.pos.x, r1.object_id, r1.system_id, r1.auto_id),
        (20.0, 0x99, 4, 2)
    );
}

#[test]
fn objectives_replace_the_map_queue_their_requests_and_reset_the_waypoints() {
    let mut waypoints = PlayerWaypoints::default();
    assert!(waypoints.add(Vector::ZERO, 1, 0));
    let mut paths = BestPaths::default();
    let mut first = FmtStr::new(100);
    first.append_base(0x1234);
    let mut second = FmtStr::new(101);
    second.append_nav_marker([7, 0, 1.5f32.to_bits(), 0, (-2.0f32).to_bits()]);
    let info = SetMissionObjectives {
        field_00: 9,
        state: 3,
        text_a: FmtStr::new(50).flatten().unwrap(),
        text_b: FmtStr::new(51).flatten().unwrap(),
        objectives: vec![objective(0xb3, &first), objective(0x0a, &second)],
    };
    paths.set_objectives(&info, &mut waypoints);
    assert_eq!(waypoints.count(), 0, "the waypoints reset");
    assert!(paths.nav_map_route_changed && paths.route_generation == 1);
    assert_eq!(paths.waypoint_count(), 2);
    // 0xb3: 0x80 and 0x20 and 0x10 queued in that order, the kind kept.
    assert_eq!(
        paths.story_requests,
        [
            StoryRequest::Reset,
            StoryRequest::AddHistory(first.clone()),
            StoryRequest::PushPending(first.clone())
        ]
    );
    assert_eq!(paths.waypoint(0).map(|w| w.state), Some(3));
    assert_eq!(paths.first_not_kind_3(), 1);
    assert!(paths.has_text());
    assert_eq!(paths.first().map(|p| p.field_50), Some(3));
    // The places: a base, then a marker's system and position.
    assert_eq!(
        BestPaths::places(paths.waypoint(0).unwrap()),
        (Some(WaypointPlace::Base(0x1234)), None)
    );
    assert_eq!(
        BestPaths::places(paths.waypoint(1).unwrap()).1,
        Some(WaypointPlace::Marker {
            system: 7,
            pos: Vector::new(1.5, 0.0, -2.0)
        })
    );
    // The hash: from the mad-lib, rotate then add the base's id.
    assert_eq!(paths.waypoint_hash(0), (100u32 << 1).wrapping_add(0x1234));
    assert_eq!(paths.waypoint_hash(5), 0);
}

#[test]
fn a_cleared_title_with_waypoints_and_field_seven_stops_after_emptying() {
    let mut waypoints = PlayerWaypoints::default();
    assert!(waypoints.add(Vector::ZERO, 1, 0));
    let mut paths = BestPaths::default();
    paths.paths.insert(1, BestPath::default());
    let info = SetMissionObjectives {
        field_00: 2,
        state: 7,
        text_a: FmtStr::new(1).flatten().unwrap(),
        text_b: Vec::new(),
        objectives: vec![objective(0, &FmtStr::new(3))],
    };
    paths.set_objectives(&info, &mut waypoints);
    assert!(paths.paths.is_empty());
    assert_eq!(waypoints.count(), 1, "kept");
    assert!(!paths.nav_map_route_changed);
}

/// A client with solars docking at bases and a vibe's ship.
#[derive(Default)]
struct World {
    player_system: u32,
    bases: Vec<(u32, u32)>,
    solars: Vec<(u32, u32, Vector)>,
    vibes: Vec<(u32, u32)>,
}

impl PlaceWorld for World {
    fn player_system(&self) -> u32 {
        self.player_system
    }
    fn base_system(&self, base: u32) -> Option<u32> {
        self.bases.iter().find(|b| b.0 == base).map(|b| b.1)
    }
    fn solar_docking_at(&self, base: u32) -> Option<u32> {
        self.solars.iter().find(|s| s.1 == base).map(|s| s.0)
    }
    fn eq_obj_by_vibe(&self, vibe: u32) -> Option<u32> {
        self.vibes.iter().find(|v| v.0 == vibe).map(|v| v.1)
    }
    fn object_exists(&self, id: u32) -> bool {
        self.solars.iter().any(|s| s.0 == id) || self.vibes.iter().any(|v| v.1 == id)
    }
    fn object_position(&self, id: u32) -> Option<Vector> {
        self.solars.iter().find(|s| s.0 == id).map(|s| s.2)
    }
}

fn record(fmt: FmtStr) -> BestPathWaypoint {
    BestPathWaypoint {
        marker: fmt,
        state: 0,
    }
}

#[test]
fn a_base_resolves_to_its_solar_in_the_players_system_and_a_miss_is_kept() {
    let mut w = World {
        player_system: 5,
        bases: vec![(0x100, 5), (0x200, 6)],
        ..World::default()
    };
    let mut fmt = FmtStr::new(1);
    fmt.append_base(0x100);
    let wp = record(fmt);
    let mut r = BaseResolver::default();
    // Searched before the solar exists: none, and not searched again.
    assert_eq!(resolve_object(&wp, &mut r, &w), None);
    w.solars.push((77, 0x100, Vector::new(1.0, 2.0, 3.0)));
    assert_eq!(resolve_object(&wp, &mut r, &w), None, "the miss is kept");
    // Another base, then back: searched afresh.
    let mut other = FmtStr::new(1);
    other.append_base(0x200);
    assert_eq!(
        resolve_object(&record(other), &mut r, &w),
        None,
        "another system"
    );
    assert_eq!(resolve_object(&wp, &mut r, &w), Some(77));
    assert_eq!(
        resolve_position(&wp, &mut r, &w),
        Some((Vector::new(1.0, 2.0, 3.0), 5))
    );
    // The solar goes: the watch lets go.
    w.solars.clear();
    assert_eq!(resolve_object(&wp, &mut r, &w), None);
}

#[test]
fn a_reputation_token_finds_its_ship_and_a_marker_gives_its_place() {
    let w = World {
        player_system: 5,
        vibes: vec![(42, 9)],
        ..World::default()
    };
    let mut r = BaseResolver::default();
    let mut rep = FmtStr::new(1);
    rep.append_rep_instance(42);
    assert_eq!(resolve_object(&record(rep), &mut r, &w), Some(9));
    let mut nav = FmtStr::new(1);
    nav.append_nav_marker([8, 0, 4.0f32.to_bits(), 0, 0]);
    assert_eq!(
        resolve_position(&record(nav), &mut r, &w),
        Some((Vector::new(4.0, 0.0, 0.0), 8))
    );
    assert_eq!(resolve_position(&record(FmtStr::new(1)), &mut r, &w), None);
}

#[test]
fn a_replaced_objective_takes_the_text_and_type_and_a_state_change_only_the_state() {
    let mut waypoints = PlayerWaypoints::default();
    let mut paths = BestPaths::default();
    let first = FmtStr::new(100);
    let info = SetMissionObjectives {
        field_00: 9,
        state: 3,
        text_a: FmtStr::new(50).flatten().unwrap(),
        text_b: FmtStr::new(51).flatten().unwrap(),
        objectives: vec![objective(0x01, &first), objective(0x02, &first)],
    };
    paths.set_objectives(&info, &mut waypoints);
    let replaced = FmtStr::new(200);
    paths.replace_objective(9, 1, &replaced.flatten().unwrap(), 0x05);
    let w = paths.waypoint(1).expect("the record");
    assert_eq!((w.marker.mad_lib_id, w.state), (200, 0x05));
    paths.set_objective_state(9, 0, 0x07);
    assert_eq!(paths.waypoint(0).map(|w| w.state), Some(0x07));
    // An unknown mission's state changes nothing; a record that is not
    // there is left alone (D2021).
    paths.set_objective_state(8, 0, 0x09);
    paths.set_objective_state(9, 5, 0x09);
    paths.replace_objective(9, 5, &replaced.flatten().unwrap(), 0x09);
    assert_eq!(paths.waypoint(0).map(|w| w.state), Some(0x07));
    assert_eq!(paths.waypoint_count(), 2);
    // A replace on an unknown mission makes its (empty) path, as
    // `operator[]` does, after the first one.
    paths.replace_objective(12, 0, &replaced.flatten().unwrap(), 0x01);
    assert_eq!(paths.first().map(|p| p.waypoints.len()), Some(2));
}

/// `RequestBestPathbaseline`'s request: its words at their offsets, the
/// rest zero.
#[test]
fn the_best_path_request_lays_out_its_words() {
    let data = super::best_path_request(
        7,
        Vector::new(1.0, 2.0, 3.0),
        0x1111,
        Vector::new(4.0, 5.0, 6.0),
        0x2222,
    );
    assert_eq!(data.len(), 0x34);
    let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    assert_eq!(word(0), 7);
    assert_eq!(word(4), 2);
    assert_eq!(word(8), 0);
    assert_eq!(
        [word(0xc), word(0x10), word(0x14)].map(f32::from_bits),
        [1.0, 2.0, 3.0]
    );
    assert_eq!(word(0x18), 0);
    assert_eq!(word(0x1c), 0x1111);
    assert_eq!(
        [word(0x20), word(0x24), word(0x28)].map(f32::from_bits),
        [4.0, 5.0, 6.0]
    );
    assert_eq!(word(0x2c), 0);
    assert_eq!(word(0x30), 0x2222);
}
