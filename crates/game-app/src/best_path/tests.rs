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
    assert!(paths.nav_map_route_changed && paths.contact_list_refresh);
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
