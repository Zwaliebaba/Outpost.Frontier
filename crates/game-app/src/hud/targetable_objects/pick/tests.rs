use neuron_client::ui::widescreen::Surface;

use super::super::contacts::{NavTarget, Pickable, RayObject, ScanObject, ScenePlayer};
use super::super::targeting::Projection;
use super::*;

fn projection((x, y): (f32, f32), radius: f32, distance: f32) -> Projection {
    Projection {
        point: Some(Vector::new(x, y, 0.0)),
        screen_radius: Some(radius),
        distance,
    }
}

fn contact(id: u32, at: (f32, f32), radius: f32, distance: f32) -> Option<ScanObject> {
    Some(ScanObject {
        id,
        position: Vector::new(0.0, 0.0, -distance),
        type_bits: Some(0x1_0000),
        projection: projection(at, radius, distance),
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
        surface: Surface::new(1000, 800),
        ..ContactScene::default()
    }
}

fn pick(scene: &ContactScene, cursor: (i32, i32), quiet: bool) -> PickResult {
    let mut state = ContactState::default();
    pick_under_cursor(&mut state, scene, &PickHover::default(), cursor, quiet)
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
fn the_pick_takes_the_hot_contact_or_its_solar_parent() {
    let mut s = scene(vec![
        contact(4, (100.0, 100.0), 20.0, 300.0),
        contact(5, (500.0, 400.0), 20.0, 300.0),
    ]);
    let r = pick(&s, (505, 395), false);
    assert!(r.picked);
    assert_eq!(
        (r.id, r.sub_obj_id, r.nav_select),
        (5, SUBOBJ_ID_NONE, None)
    );
    // A solar whose parent the client knows picks the parent.
    s.scans[1].as_mut().unwrap().parent = Parent::Known {
        id: 77,
        solar: false,
    };
    assert_eq!(pick(&s, (505, 395), true).id, 77);
    // Nothing under the cursor, no ray, no solar, no hostile: nothing.
    let r = pick(&s, (900, 700), false);
    assert_eq!((r.picked, r.id), (false, 0));
    // Without the player's ship: nothing at all.
    s.player = Some(ScenePlayer {
        ship: false,
        position: Vector::ZERO,
    });
    assert_eq!(pick(&s, (505, 395), false), PickResult::none());
}

#[test]
fn the_waypoint_bracket_wins_unless_a_hot_bracket_is_not_larger() {
    let mut s = scene(vec![contact(5, (500.0, 400.0), 20.0, 300.0)]);
    s.waypoint = Some(NavTarget {
        world: Vector::ZERO,
        object_id: 0,
        projection: projection((500.0, 400.0), 40.0, 3000.0),
    });
    // The hot bracket (20) is not larger than the waypoint's (40).
    let r = pick(&s, (500, 400), false);
    assert_eq!((r.picked, r.id), (true, 5));
    // A larger hot bracket: the waypoint, selected, "not quiet".
    s.scans[0].as_mut().unwrap().projection = projection((500.0, 400.0), 60.0, 300.0);
    let r = pick(&s, (500, 400), false);
    assert_eq!(
        (r.picked, r.id, r.nav_select),
        (true, 0, Some(NavSelect::PlayerWaypoint))
    );
    let r = pick(&s, (500, 400), true);
    assert_eq!((r.picked, r.id, r.nav_select), (false, 0, None));
    // No hot contact: the best path's bracket.
    s.scans.clear();
    s.waypoint = None;
    s.best_path = Some(NavTarget {
        world: Vector::ZERO,
        object_id: 0,
        projection: projection((300.0, 300.0), 10.0, 3000.0),
    });
    // Its bracket is raised to 30.
    let r = pick(&s, (329, 300), false);
    assert_eq!(r.nav_select, Some(NavSelect::BestPath));
}

#[test]
fn a_forced_id_or_a_hovered_waypoint_decides_before_the_rebuild() {
    let s = scene(vec![contact(5, (500.0, 400.0), 20.0, 300.0)]);
    let mut state = ContactState::default();
    let hover = PickHover {
        override_id: 42,
        record: None,
    };
    let r = pick_under_cursor(&mut state, &s, &hover, (500, 400), true);
    assert_eq!((r.picked, r.id), (true, 42));
    assert!(state.contacts.is_empty(), "no rebuild");
    let record = ContactRecord {
        is_best_path: true,
        ..ContactRecord::default()
    };
    let hover = PickHover {
        override_id: 0,
        record: Some(HoverRecord::Contact(record)),
    };
    let r = pick_under_cursor(&mut state, &s, &hover, (500, 400), false);
    assert_eq!(
        (r.picked, r.id, r.nav_select),
        (true, 0, Some(NavSelect::BestPath))
    );
    let hover = PickHover {
        override_id: 0,
        record: Some(HoverRecord::Waypoint),
    };
    let r = pick_under_cursor(&mut state, &s, &hover, (500, 400), true);
    assert_eq!((r.picked, r.nav_select), (false, None));
}

#[test]
fn the_ray_target_is_picked_by_type_distance_and_radar_range() {
    let mut s = scene(Vec::new());
    // Within 45 radii.
    s.ray = Some(ray(8, 440.0, 10.0));
    assert_eq!(pick_ray_target(&s), (8, SUBOBJ_ID_NONE));
    // Past them, unless of the type bits 7.
    s.ray = Some(ray(8, 460.0, 10.0));
    assert_eq!(pick_ray_target(&s).0, 0);
    s.ray = Some(RayObject {
        type_bits: 0x4,
        ..ray(8, 460.0, 10.0)
    });
    assert_eq!(pick_ray_target(&s).0, 8);
    // Never of the type bits 0x20004000.
    s.ray = Some(RayObject {
        type_bits: 0x4004,
        ..ray(8, 10.0, 10.0)
    });
    assert_eq!(pick_ray_target(&s).0, 0);
    // A radar range under 2500 the surface must lie within.
    s.ray = Some(RayObject {
        type_bits: 0x4,
        ..ray(8, 2010.0, 10.0)
    });
    s.radar_range = Some(1999.0);
    assert_eq!(pick_ray_target(&s).0, 0);
    s.radar_range = Some(2000.0);
    assert_eq!(pick_ray_target(&s).0, 8);
}

#[test]
fn an_equipped_ray_target_gives_its_sub_object_and_a_solar_its_parent() {
    let mut s = scene(Vec::new());
    s.ray = Some(RayObject {
        equipped: true,
        sub_obj_id: 0x21,
        ..ray(8, 100.0, 10.0)
    });
    assert_eq!(pick_ray_target(&s), (8, 0x21));
    // The root is reported as none.
    s.ray = Some(RayObject {
        equipped: true,
        sub_obj_id: game_sim::equip::SUBOBJ_ID_ROOT,
        ..ray(8, 100.0, 10.0)
    });
    assert_eq!(pick_ray_target(&s), (8, SUBOBJ_ID_NONE));
    // A known parent: its id, with the child's sub-object; even past the
    // reach that left the child unpicked.
    s.ray = Some(RayObject {
        equipped: true,
        sub_obj_id: 3,
        parent: Parent::Known {
            id: 50,
            solar: true,
        },
        ..ray(8, 1000.0, 10.0)
    });
    assert_eq!(pick_ray_target(&s), (50, 3));
    // The pick resolves the ray when nothing is bracketed.
    let r = pick(&s, (10, 10), false);
    assert_eq!((r.picked, r.id, r.sub_obj_id), (true, 50, 3));
}

#[test]
fn a_pickable_solar_near_the_cursor_is_the_fallback_within_11000() {
    let mut s = scene(Vec::new());
    s.pickables = vec![
        Pickable {
            id: 20,
            position: Vector::new(0.0, 0.0, -9000.0),
            projection: projection((400.0, 300.0), 10.0, 9000.0),
        },
        Pickable {
            id: 21,
            position: Vector::new(0.0, 0.0, -8000.0),
            projection: projection((410.0, 300.0), 10.0, 8000.0),
        },
    ];
    // Inside both doubled brackets: the nearer.
    assert_eq!(
        find_pickable_near_cursor(&s, (405, 300)).map(|p| p.id),
        Some(21)
    );
    // The doubled bracket: 20 from its centre still holds the cursor.
    assert_eq!(
        find_pickable_near_cursor(&s, (380, 300)).map(|p| p.id),
        Some(20)
    );
    assert_eq!(find_pickable_near_cursor(&s, (379, 300)), None);
    let r = pick(&s, (405, 300), false);
    assert_eq!((r.picked, r.id), (true, 21));
    // At 11000 or farther: none.
    s.pickables.truncate(1);
    s.pickables[0].projection.distance = 11000.0;
    assert_eq!(find_pickable_near_cursor(&s, (400, 300)), None);
}

fn hostile(id: u32, at: (f32, f32), radius: f32, distance: f32) -> Option<ScanObject> {
    Some(ScanObject {
        hostile: true,
        ..contact(id, at, radius, distance).unwrap()
    })
}

#[test]
fn a_hostile_contact_near_the_cursor_takes_over_when_nearer_the_camera() {
    // The hostile's bracket does not hold the cursor, its circle within
    // 0.003 of the surface's width does.
    let mut s = scene(vec![hostile(30, (500.0, 400.0), 10.0, 900.0)]);
    let cursor = (540, 400);
    let mut state = ContactState::default();
    super::super::contacts::rebuild_contacts(&mut state, &s, cursor);
    assert_eq!(state.hot_index, -1);
    assert_eq!(
        find_hostile_contact_near_cursor(&s, &state, cursor),
        Some(0)
    );
    // Not hostile, or not of the type 0x10000: none.
    s.scans[0].as_mut().unwrap().hostile = false;
    assert_eq!(find_hostile_contact_near_cursor(&s, &state, cursor), None);
    s.scans[0] = hostile(30, (500.0, 400.0), 10.0, 900.0);
    // With a ray pick the limit is +inf: the hostile takes over.
    s.ray = Some(ray(8, 100.0, 10.0));
    let r = pick(&s, cursor, false);
    assert_eq!((r.id, r.hostile_assist), (30, true));
    // With a pickable solar nearer the camera, the solar stays.
    s.ray = None;
    s.pickables = vec![Pickable {
        id: 20,
        position: Vector::new(0.0, 0.0, -500.0),
        projection: projection((540.0, 400.0), 10.0, 500.0),
    }];
    let r = pick(&s, cursor, false);
    assert_eq!((r.id, r.hostile_assist), (20, false));
    // Farther than the hostile: the hostile.
    s.pickables[0].position = Vector::new(0.0, 0.0, -1000.0);
    assert_eq!(pick(&s, cursor, false).id, 30);
    // Neither: the argument's dword as the limit (+0 or the smallest
    // denormal), which no hostile beats.
    s.pickables.clear();
    let r = pick(&s, cursor, false);
    assert_eq!((r.picked, r.id), (false, 0));
    assert_eq!(pick(&s, cursor, true).id, 0);
}

#[test]
fn the_hostile_search_pairs_scan_entries_with_records_by_index() {
    // A gone entry first: the hostile at scan index 1 reads record 1,
    // the friendly ship's at scan index 2.
    let s = scene(vec![
        None,
        hostile(30, (100.0, 100.0), 10.0, 900.0),
        contact(31, (500.0, 400.0), 10.0, 700.0),
    ]);
    let mut state = ContactState::default();
    super::super::contacts::rebuild_contacts(&mut state, &s, (0, 0));
    assert_eq!(state.contacts.len(), 2);
    assert_eq!(
        find_hostile_contact_near_cursor(&s, &state, (500, 400)),
        Some(1)
    );
    // At its own bracket: its record is not at its index.
    assert_eq!(
        find_hostile_contact_near_cursor(&s, &state, (100, 100)),
        None
    );
}

#[test]
fn a_press_picks_quietly_and_the_release_sends_the_pick() {
    use super::super::HudTargetableObjects;
    let mut t = HudTargetableObjects {
        scene: Some(scene(vec![contact(5, (500.0, 400.0), 20.0, 300.0)])),
        ..HudTargetableObjects::default()
    };
    assert!(!t.on_pick_event((500, 400), true));
    assert!(t.pick_pending);
    assert_eq!(t.pick_id, 5);
    // The release sends what the press found, wherever the cursor went.
    assert!(t.on_pick_event((10, 10), false));
    assert_eq!(t.pending_select, Some((5, SUBOBJ_ID_NONE)));
    assert!(!t.pick_pending);
    // A release with nothing standing picks itself; nothing: not taken.
    t.pending_select = None;
    t.pick_id = 0;
    assert!(!t.on_pick_event((10, 10), false));
    assert_eq!(t.pending_select, None);
    // Mouse flight held past its threshold while unlocked: no pick.
    t.mouse_flight_unlocked = true;
    t.mouse_flight_hold_reached = true;
    assert!(!t.on_pick_event((500, 400), false));
    // Without a scene (no draw): nothing.
    t.mouse_flight_hold_reached = false;
    t.scene = None;
    assert!(!t.on_pick_event((500, 400), false));
}

/// D1283: the click's pick reads the world at the click through the view
/// the last `Render` kept (an empty world: the ray hits nothing and the
/// scene has no player, so nothing is picked); without a kept view the
/// pick reads nothing and the old scene stays.
#[test]
fn the_served_pick_reads_the_scene_again_through_the_kept_view() {
    use std::sync::Arc;

    use game_sim::data::config::GameData;
    use game_sim::object::World;
    use game_sim::object::world::WorldConfig;
    use neuron_client::ui::camera::Camera;
    use neuron_client::ui::tree::Ui;
    use neuron_client::ui::widescreen::Surface;

    use super::super::{HudTargetableObjects, PickView, serve_pick};

    let mut world = World::new(Arc::new(GameData::default()), WorldConfig::default());
    let objects = crate::objects::ClientObjects::default();
    let mut ui = Ui::new(Surface::new(800, 600));
    let stale = scene(vec![contact(5, (500.0, 400.0), 20.0, 300.0)]);
    let window = ui.alloc(Some(Box::new(HudTargetableObjects {
        scene: Some(stale.clone()),
        ..HudTargetableObjects::default()
    })));
    // No view kept: nothing read, nothing picked.
    assert!(!serve_pick(
        &mut ui,
        window,
        (500, 400),
        false,
        None,
        &mut world,
        &objects
    ));
    let t = ui.widget::<HudTargetableObjects>(window).expect("live");
    assert_eq!(t.scene.as_ref(), Some(&stale));
    // With the view: the scene is the world's now, which has no player.
    ui.widget_mut::<HudTargetableObjects>(window)
        .expect("live")
        .pick_view = Some(PickView {
        listener: Camera::new(Surface::new(800, 600)),
        system: 0,
        ship: None,
    });
    assert!(!serve_pick(
        &mut ui,
        window,
        (500, 400),
        false,
        None,
        &mut world,
        &objects
    ));
    let t = ui.widget::<HudTargetableObjects>(window).expect("live");
    assert!(
        t.scene
            .as_ref()
            .is_some_and(|s| s.player.is_none() && s.scans.is_empty())
    );
    assert_eq!(t.pending_select, None);

    // No kept view (no `Render` draw: the HUD off, nothing watched), but
    // the space state's view at the click (D1283): the scene is read.
    let window = ui.alloc(Some(Box::new(HudTargetableObjects {
        scene: Some(stale.clone()),
        ..HudTargetableObjects::default()
    })));
    let live = PickView {
        listener: Camera::new(Surface::new(800, 600)),
        system: 0,
        ship: None,
    };
    assert!(!serve_pick(
        &mut ui,
        window,
        (500, 400),
        false,
        Some(live),
        &mut world,
        &objects
    ));
    let t = ui.widget::<HudTargetableObjects>(window).expect("live");
    assert!(t.scene.as_ref().is_some_and(|s| s.player.is_none()));
    assert_ne!(t.scene.as_ref(), Some(&stale));
}
