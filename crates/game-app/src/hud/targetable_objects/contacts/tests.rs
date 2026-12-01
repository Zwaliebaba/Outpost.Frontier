use super::*;

/// An object on screen at `(x, y)` with the bracket `radius`, `distance`
/// from the player.
fn on_screen(id: u32, (x, y): (f32, f32), radius: f32, distance: f32) -> Option<ScanObject> {
    Some(ScanObject {
        id,
        type_bits: Some(0x1_0000),
        projection: Projection {
            point: Some(Vector::new(x, y, 0.0)),
            screen_radius: Some(radius),
            distance,
        },
        ..ScanObject::default()
    })
}

fn scene(scans: Vec<Option<ScanObject>>) -> ContactScene {
    ContactScene {
        player: Some(ScenePlayer {
            ship: true,
            position: Vector::ZERO,
        }),
        scans,
        surface: Surface::new(1024, 768),
        ..ContactScene::default()
    }
}

fn rebuilt(scene: &ContactScene, cursor: (i32, i32)) -> ContactState {
    let mut state = ContactState::default();
    rebuild_contacts(&mut state, scene, cursor);
    state
}

#[test]
fn the_hot_choice_takes_any_other_radius_and_an_equal_one_not_farther() {
    // No candidate yet: any radius but the start's takes it.
    assert!(takes_hot(false, 20.0, 500.0, 1.0e8, 0.0));
    // A candidate: a larger radius takes it, and so does a smaller one
    // (the C++'s second test); an equal radius only when not farther.
    assert!(takes_hot(true, 30.0, 900.0, 20.0, 100.0));
    assert!(takes_hot(true, 10.0, 900.0, 20.0, 100.0));
    assert!(takes_hot(true, 20.0, 100.0, 20.0, 100.0));
    assert!(takes_hot(true, 20.0, 50.0, 20.0, 100.0));
    assert!(!takes_hot(true, 20.0, 150.0, 20.0, 100.0));
    // Unordered radii take it.
    assert!(takes_hot(true, f32::NAN, 150.0, 20.0, 100.0));
}

#[test]
fn the_hot_contact_is_the_later_bracket_unless_an_equal_one_is_farther() {
    let cursor = (500, 400);
    // A larger bracket after a smaller one, and a smaller after a larger:
    // the later one either way.
    for (first, second) in [(20.0, 30.0), (30.0, 20.0)] {
        let s = scene(vec![
            on_screen(1, (500.0, 400.0), first, 100.0),
            on_screen(2, (505.0, 400.0), second, 900.0),
        ]);
        let state = rebuilt(&s, cursor);
        assert_eq!(state.hot_index, 1, "{first} then {second}");
        assert_eq!(state.hot_screen_radius, second);
        assert_eq!(
            state.contacts.iter().map(|c| c.hot).collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(state.ray_object, None);
    }
    // Equal brackets: the nearer, whichever comes first; equally near, the
    // later.
    let s = scene(vec![
        on_screen(1, (500.0, 400.0), 25.0, 100.0),
        on_screen(2, (500.0, 400.0), 25.0, 300.0),
    ]);
    assert_eq!(rebuilt(&s, cursor).hot_index, 0);
    let s = scene(vec![
        on_screen(1, (500.0, 400.0), 25.0, 300.0),
        on_screen(2, (500.0, 400.0), 25.0, 100.0),
    ]);
    assert_eq!(rebuilt(&s, cursor).hot_index, 1);
    let s = scene(vec![
        on_screen(1, (500.0, 400.0), 25.0, 100.0),
        on_screen(2, (500.0, 400.0), 25.0, 100.0),
    ]);
    assert_eq!(rebuilt(&s, cursor).hot_index, 1);
}

#[test]
fn the_bracket_holds_the_cursor_on_its_edges() {
    let s = scene(vec![on_screen(1, (500.0, 400.0), 20.0, 100.0)]);
    assert_eq!(rebuilt(&s, (520, 380)).hot_index, 0);
    assert_eq!(rebuilt(&s, (480, 420)).hot_index, 0);
    assert_eq!(rebuilt(&s, (521, 400)).hot_index, -1);
    assert_eq!(rebuilt(&s, (500, 379)).hot_index, -1);
}

#[test]
fn records_are_filled_only_with_the_player_ship_and_untargetable_types_stop_early() {
    let mut s = scene(vec![
        on_screen(1, (100.0, 100.0), 20.0, 100.0),
        Some(ScanObject {
            id: 2,
            type_bits: Some(0x4000),
            player_ship: true,
            ..on_screen(2, (500.0, 400.0), 20.0, 100.0).unwrap()
        }),
        Some(ScanObject {
            id: 3,
            type_bits: None,
            ..on_screen(3, (500.0, 400.0), 20.0, 100.0).unwrap()
        }),
        Some(ScanObject {
            id: 4,
            projection: Projection {
                point: Some(Vector::new(0.0, 0.0, 0.0)),
                screen_radius: None,
                distance: 7000.0,
            },
            ..on_screen(4, (0.0, 0.0), 0.0, 0.0).unwrap()
        }),
    ]);
    let state = rebuilt(&s, (500, 400));
    assert_eq!(state.contacts.len(), 4);
    let c = &state.contacts;
    assert!(c[0].on_screen && c[0].type_flags == 0x1_0000 && c[0].object_id == 1);
    // The type bits 0x20004000: the player flag set, the type not.
    assert_eq!(
        (
            c[1].object_id,
            c[1].player_ship,
            c[1].type_flags,
            c[1].on_screen
        ),
        (2, true, 0, false)
    );
    // No type: the id only.
    assert_eq!((c[2].object_id, c[2].player_ship), (3, false));
    // Off screen: the type and the distance.
    assert_eq!(
        (c[3].type_flags, c[3].distance, c[3].on_screen),
        (0x1_0000, 7000.0, false)
    );
    assert!(c.iter().all(|r| r.valid && !r.hot));
    assert_eq!(state.hot_index, -1);
    // Without the player's ship: blank records.
    s.player = Some(ScenePlayer {
        ship: false,
        position: Vector::ZERO,
    });
    let state = rebuilt(&s, (100, 100));
    assert_eq!(state.contacts.len(), 4);
    assert!(state.contacts.iter().all(|r| *r
        == ContactRecord {
            valid: true,
            ..ContactRecord::default()
        }));
    assert_eq!(state.hot_index, -1);
}

#[test]
fn the_scan_index_marks_the_record_at_that_index_of_the_vector() {
    // A gone entry first: the scan index of the bracketed object is one
    // past its record. Object 2's bracket marks object 3's record.
    let s = scene(vec![
        None,
        on_screen(2, (500.0, 400.0), 20.0, 100.0),
        on_screen(3, (100.0, 100.0), 20.0, 100.0),
    ]);
    let state = rebuilt(&s, (500, 400));
    assert_eq!(state.hot_index, 1);
    assert_eq!(state.contacts.len(), 2);
    assert_eq!(
        state
            .contacts
            .iter()
            .map(|c| (c.object_id, c.hot))
            .collect::<Vec<_>>(),
        [(2, false), (3, true)]
    );
    // The last object's index is past the vector: nothing is marked.
    let state = rebuilt(&s, (100, 100));
    assert_eq!(state.hot_index, 2);
    assert!(state.contacts.iter().all(|c| !c.hot));
}

fn ray(id: u32, distance: f32, radius: f32) -> RayObject {
    RayObject {
        id,
        simple: true,
        radius,
        center: Vector::new(0.0, 0.0, -distance),
        ..RayObject::default()
    }
}

#[test]
fn without_a_bracket_the_ray_object_within_45_radii_is_hot() {
    let mut s = scene(vec![
        on_screen(5, (100.0, 100.0), 20.0, 100.0),
        on_screen(7, (200.0, 100.0), 20.0, 100.0),
    ]);
    s.ray = Some(ray(7, 440.0, 10.0));
    let state = rebuilt(&s, (600, 600));
    assert_eq!(state.ray_object, Some(7));
    assert_eq!(state.hot_index, 1);
    assert!(state.contacts[1].hot);
    // The hot radius stays at the start's.
    assert_eq!(state.hot_screen_radius, 1.0e8);
    // At 45 radii or past: nothing.
    s.ray = Some(ray(7, 450.0, 10.0));
    let state = rebuilt(&s, (600, 600));
    assert_eq!((state.ray_object, state.hot_index), (None, -1));
    // An unscanned ray object is remembered without a hot contact.
    s.ray = Some(ray(9, 100.0, 10.0));
    let state = rebuilt(&s, (600, 600));
    assert_eq!((state.ray_object, state.hot_index), (Some(9), -1));
    // The type bits 0x20004000, or not a `CSimple`: nothing.
    s.ray = Some(RayObject {
        type_bits: 0x2000_0000,
        ..ray(7, 100.0, 10.0)
    });
    assert_eq!(rebuilt(&s, (600, 600)).ray_object, None);
    s.ray = Some(RayObject {
        simple: false,
        ..ray(7, 100.0, 10.0)
    });
    assert_eq!(rebuilt(&s, (600, 600)).ray_object, None);
    // A bracket under the cursor wins over the ray.
    s.ray = Some(ray(7, 100.0, 10.0));
    let state = rebuilt(&s, (100, 100));
    assert_eq!((state.ray_object, state.hot_index), (None, 0));
    // Without the player's ship: no fallback.
    s.player = Some(ScenePlayer {
        ship: false,
        position: Vector::ZERO,
    });
    assert_eq!(rebuilt(&s, (600, 600)).ray_object, None);
}

#[test]
fn a_ray_solar_with_a_parent_stands_for_the_parent() {
    let mut s = scene(vec![
        on_screen(5, (100.0, 100.0), 20.0, 100.0),
        on_screen(6, (200.0, 100.0), 20.0, 100.0),
    ]);
    let child = |parent| RayObject {
        parent,
        ..ray(6, 100.0, 10.0)
    };
    s.ray = Some(child(Parent::Known { id: 5, solar: true }));
    let state = rebuilt(&s, (600, 600));
    assert_eq!((state.ray_object, state.hot_index), (Some(5), 0));
    // A known parent that is no solar ends the fallback; an unknown one
    // leaves the child.
    s.ray = Some(child(Parent::Known {
        id: 5,
        solar: false,
    }));
    assert_eq!(rebuilt(&s, (600, 600)).ray_object, None);
    s.ray = Some(child(Parent::Unknown));
    let state = rebuilt(&s, (600, 600));
    assert_eq!((state.ray_object, state.hot_index), (Some(6), 1));
}

#[test]
fn the_waypoint_records_take_their_targets_with_a_bracket_of_30_at_least() {
    let mut s = scene(Vec::new());
    let mut state = ContactState::default();
    assert!(state.waypoint.valid && state.waypoint.is_waypoint);
    assert_eq!(state.best_path.type_flags, 0x200);
    rebuild_contacts(&mut state, &s, (0, 0));
    assert!(!state.waypoint.valid && !state.best_path.valid);
    s.waypoint = Some(NavTarget {
        world: Vector::new(1.0, 2.0, 3.0),
        object_id: 9,
        projection: Projection {
            point: Some(Vector::new(10.0, 20.0, 0.0)),
            screen_radius: Some(12.0),
            distance: 4000.0,
        },
    });
    s.best_path = Some(NavTarget {
        world: Vector::new(4.0, 5.0, 6.0),
        object_id: 0,
        projection: Projection {
            point: Some(Vector::new(0.0, 767.0, 0.0)),
            screen_radius: None,
            distance: 9000.0,
        },
    });
    s.scans = vec![on_screen(9, (500.0, 400.0), 20.0, 100.0)];
    rebuild_contacts(&mut state, &s, (0, 0));
    let w = state.waypoint;
    assert!(w.valid && w.on_screen);
    assert_eq!(
        (w.object_id, w.screen_radius, w.distance),
        (9, 30.0, 4000.0)
    );
    // Off screen: the clamped point written, the radius raised from 0.
    let b = state.best_path;
    assert!(b.valid && !b.on_screen);
    assert_eq!(
        (b.screen, b.screen_radius),
        (Vector::new(0.0, 767.0, 0.0), 30.0)
    );
    // The scanned object of the nav waypoint is marked.
    assert!(state.contacts[0].is_waypoint && !state.contacts[0].is_best_path);
}
