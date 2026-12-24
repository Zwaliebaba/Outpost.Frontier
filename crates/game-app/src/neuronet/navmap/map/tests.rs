use super::*;
use crate::best_path::{BestPath, BestPathWaypoint};
use crate::neuronet::navmap::{NavMapObject, NavMapSystem, NavMapWaypoint};
use neuron_client::ui::control::{MeshLoader, UserFloats};
use neuron_client::ui::quad_batch::QuadBatcher;
use neuron_client::ui::widescreen::Surface;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A mesh that keeps its path, transform and floats; its instance is the
/// loader's count when it was loaded.
struct TestMesh {
    instance: u32,
    transform: Transform,
    floats: UserFloats,
}

impl ControlMesh for TestMesh {
    fn transform(&self) -> Transform {
        self.transform
    }
    fn set_position(&mut self, position: Vector) {
        self.transform.translation = position;
    }
    fn set_orientation(&mut self, orientation: Matrix) {
        self.transform.rotation = orientation;
    }
    fn set_transform(&mut self, transform: Transform) {
        self.transform = transform;
    }
    fn hardpoint(&self, _: &[u8]) -> Option<Transform> {
        None
    }
    fn engine_instance(&self) -> Option<u32> {
        Some(self.instance)
    }
    fn user_floats(&self) -> Option<UserFloats> {
        Some(self.floats.clone())
    }
}

/// The loader's record of each load: the path and the material.
pub(in crate::neuronet::navmap) type Loads = Rc<RefCell<Vec<(Vec<u8>, Vec<u8>)>>>;

/// Gives every path but the `missing` ones a mesh.
struct Loader {
    loads: Loads,
    missing: Vec<Vec<u8>>,
}

impl MeshLoader for Loader {
    fn load(&mut self, path: &[u8], material: &[u8]) -> Option<Box<dyn ControlMesh>> {
        if self.missing.iter().any(|m| m == path) {
            return None;
        }
        let mut loads = self.loads.borrow_mut();
        loads.push((path.to_vec(), material.to_vec()));
        Some(Box::new(TestMesh {
            instance: u32::try_from(loads.len() - 1).expect("few meshes"),
            transform: Transform::IDENTITY,
            floats: Rc::new(Cell::new([1.0; 5])),
        }))
    }
}

pub(in crate::neuronet::navmap) fn ui_with(missing: &[&[u8]]) -> (Ui, Loads) {
    let loads = Loads::default();
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.mesh_loader = Some(Box::new(Loader {
        loads: loads.clone(),
        missing: missing.iter().map(|m| m.to_vec()).collect(),
    }));
    (ui, loads)
}

fn object(nickname: &[u8], object_type: u32, pos: Vector, radius: f32) -> NavMapObject {
    NavMapObject {
        id: neuron_core::id::create_id(nickname),
        nickname: nickname.to_vec(),
        pos,
        object_type,
        solar_radius: radius,
        shape_name: [b"NAV_".as_slice(), nickname].concat(),
        visit: 1,
        ..NavMapObject::default()
    }
}

const SYSTEM: u32 = 0x1234;

/// A system of a planet east of the centre, a sun, a trade lane of three
/// rings and a type the mask leaves out.
fn input() -> NavMapInput {
    let mut middle = object(b"ring_b", 0x80, Vector::new(0.0, 0.0, 1000.0), 100.0);
    middle.prev_ring = b"ring_a".to_vec();
    middle.next_ring = b"ring_c".to_vec();
    let mut first = object(b"ring_a", 0x80, Vector::new(0.0, 0.0, 0.0), 100.0);
    first.next_ring = b"ring_b".to_vec();
    NavMapInput {
        player_system: SYSTEM,
        system: Some(Rc::new(NavMapSystem {
            system: SYSTEM,
            nav_map_scale: 1.0,
            objects: vec![
                object(b"planet", 2, Vector::new(56_000.0, 0.0, 0.0), 1000.0),
                object(b"sun", 4, Vector::new(0.0, 0.0, 0.0), 5000.0),
                first,
                middle,
                object(b"hidden", 0x4000, Vector::new(0.0, 0.0, 0.0), 100.0),
            ],
        })),
        ..NavMapInput::default()
    }
}

/// `BuildSystemItems` makes an item of each solar the mask lets through
/// (not the lane's middle ring), from `"...\SpaceObjects\" shape_name
/// ".3db"` with the items' material; a planet faces the centre; a sun's
/// alpha is 0.99.
#[test]
fn the_system_view_makes_an_item_of_each_shown_solar() {
    let (mut ui, loads) = ui_with(&[]);
    let mut state = MapState::default();
    state.build_system_items(&mut ui, &input(), false);
    let loaded: Vec<Vec<u8>> = loads.borrow().iter().map(|(p, _)| p.clone()).collect();
    let dir = SPACE_OBJECTS_DIR;
    assert_eq!(
        loaded,
        [
            [dir, b"NAV_planet.3db"].concat(),
            [dir, b"NAV_sun.3db"].concat(),
            [dir, b"NAV_ring_a.3db"].concat(),
        ]
    );
    assert!(loads.borrow().iter().all(|(_, m)| m == SPACE_OBJECTS_MAT));
    assert_eq!(state.items.len(), 3);
    // Half a turn through the reference's degree constant.
    let half = (std::f64::consts::PI * f64::from(RAD_TO_DEG)) as f32;
    assert_eq!(state.items[0].heading, half);
    assert_eq!(state.items[0].position, [56_000.0, 0.0, 0.0]);
    let sun = state.items[1]
        .mesh
        .as_deref()
        .unwrap()
        .user_floats()
        .unwrap();
    assert_eq!(sun.get()[4], 0.99);
}

/// A hidden system has no items.
#[test]
fn a_hidden_system_has_no_items() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    state.build_system_items(&mut ui, &input(), true);
    assert!(state.items.is_empty());
}

/// `PlaceItems` puts an item in the frame by its share of the extents,
/// on the items' plane, turned by its heading and sized by its radius.
#[test]
fn an_item_is_placed_in_the_frame_by_its_share_of_the_extents() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    state.build_system_items(&mut ui, &input(), false);
    state.place_items(&mut ui, &|_| 0, false);
    let t = state.items[0].mesh.as_deref().unwrap().transform();
    // x: -0.234 + 0.75 * 0.468, y: -0.234 + 0.5 * 0.468.
    assert!((t.translation.x - 0.117).abs() < 1e-6, "{t:?}");
    assert!(t.translation.y.abs() < 1e-6, "{t:?}");
    assert_eq!(t.translation.z, ITEM_DEPTH);
    // 1000 / 224000 * 0.468 * 60, turned half a turn.
    let size = 1000.0 / 224_000.0 * 0.468 * 60.0;
    assert!((t.rotation.m[0][0] + size).abs() < 1e-6, "{t:?}");
    assert!((t.rotation.m[1][1] + size).abs() < 1e-6, "{t:?}");
    assert!((t.rotation.m[2][2] - size).abs() < 1e-6, "{t:?}");
    // The sun's mesh is 1.2 times larger.
    let sun = state.items[1].mesh.as_deref().unwrap().transform();
    let sun_size = 5000.0 / 224_000.0 * 0.468 * 1.2 * 60.0;
    assert!((sun.rotation.m[0][0] - sun_size).abs() < 1e-6, "{sun:?}");
}

/// An object takes the visit map's flags, whose bit 0 shows it.
#[test]
fn the_visit_map_shows_or_hides_an_object() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    let mut input = input();
    Rc::get_mut(input.system.as_mut().unwrap()).unwrap().objects[0].visit = 0;
    state.build_system_items(&mut ui, &input, false);
    let planet = neuron_core::id::create_id(b"planet");
    state.place_items(&mut ui, &|_| 0, false);
    assert!(!state.items[0].shown);
    state.place_items(&mut ui, &|id| u8::from(id == planet), false);
    assert!(state.items[0].shown);
    assert_eq!(state.items[0].visit, 1);
}

/// Docked, the player's marker is at the base's position with no heading,
/// in the "NNM_SM_INFO_POSITION" mesh; pinned at the edge it becomes the
/// off-screen arrow; the digit meshes are tinted amber and scaled to 0.6.
#[test]
fn the_players_marker_stands_at_the_base_and_is_pinned_at_the_edge() {
    let (mut ui, loads) = ui_with(&[]);
    let mut state = MapState::default();
    let input = input();
    let place = PlayerPlace {
        base_position: Some(Vector::new(1000.0, 0.0, -2000.0)),
        ..PlayerPlace::default()
    };
    state.add_player_marker(&mut ui, &input, &place, 1, SYSTEM);
    let index = state.player_item.expect("the marker");
    assert_eq!(state.items[index].position, [1000.0, 0.0, -2000.0]);
    assert_eq!(state.items[index].heading, 0.0);
    assert!(state.items[index].shown);
    let loaded: Vec<Vec<u8>> = loads.borrow().iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(
        loaded[0],
        [SPACE_OBJECTS_DIR, b"NNM_SM_INFO_POSITION.3db"].concat()
    );
    assert_eq!(
        loaded[1],
        b"Interface\\NeuroNet\\NavMap\\NewNavMap\\waypoint0.3db".to_vec()
    );
    assert_eq!(loaded.len(), 11);
    let digit = state.digits[3].as_deref().unwrap();
    let floats = digit.user_floats().unwrap().get();
    assert_eq!(floats[0], byte_to_unit(0xF5));
    assert_eq!(floats[4], 1.0);
    assert_eq!(digit.transform().rotation.m[0][0], 0.6);

    state.items[index].position[0] = 200_000.0;
    state.place_items(&mut ui, &|_| 0, false);
    assert_eq!(state.items[index].position[0], EDGE);
    assert_eq!(state.items[index].heading, 0.0);
    assert_eq!(
        loads.borrow().last().unwrap().0,
        [SPACE_OBJECTS_DIR, b"NAV_offscreenarrow.3db"].concat()
    );
}

/// In space the marker turns with the ship's heading.
#[test]
fn in_space_the_marker_takes_the_ships_heading() {
    let state = MapState::default();
    // The ship's z axis along -x: a quarter turn.
    let mut orientation = Matrix::IDENTITY;
    orientation.m[0][2] = -1.0;
    orientation.m[2][2] = 0.0;
    let place = PlayerPlace {
        last_position: Vector::new(5.0, 6.0, 7.0),
        last_orientation: orientation,
        base_position: None,
    };
    let (pos, heading) = state.player_map_position(&place);
    assert_eq!(pos, [5.0, 6.0, 7.0]);
    let expected = -crate::hud::steer::vector_angle(-1.0, 0.0) * RAD_TO_DEG;
    let expected = if expected < 0.0 {
        expected + 360.0
    } else {
        expected
    };
    assert!((heading - expected).abs() < 1e-3, "{heading} {expected}");
}

fn record(state: u32) -> BestPathWaypoint {
    BestPathWaypoint {
        marker: game_sim::protocol::fmtstr::FmtStr::new(1),
        state,
    }
}

/// The waypoint markers: a player waypoint in the open system shows with
/// its id (first and last only), one elsewhere hides; the best path's
/// stops are numbered (kind 0xa), plain (9) or not drawn (-1).
#[test]
fn the_waypoint_markers_follow_the_waypoints_and_the_best_path() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    let mut input = input();
    input.waypoints = vec![
        NavMapWaypoint {
            auto_id: 4,
            position: Vector::new(10.0, 0.0, 20.0),
            system: SYSTEM,
            system_name_ids: None,
            object_id: 0,
        },
        NavMapWaypoint {
            auto_id: 5,
            position: Vector::new(10.0, 0.0, 20.0),
            system: SYSTEM,
            system_name_ids: None,
            object_id: 0,
        },
        NavMapWaypoint {
            auto_id: 6,
            position: Vector::new(30.0, 0.0, 40.0),
            system: 99,
            system_name_ids: None,
            object_id: 0,
        },
    ];
    input.route = Some(BestPath {
        waypoints: vec![record(0xa), record(9), record(0xa), record(3)],
        ..BestPath::default()
    });
    input.route_positions = vec![
        Some((Vector::new(1.0, 2.0, 3.0), SYSTEM)),
        Some((Vector::new(4.0, 5.0, 6.0), SYSTEM)),
        Some((Vector::new(7.0, 8.0, 9.0), 99)),
        None,
    ];
    assert!(state.refresh_waypoint_items(&mut ui, &input, SYSTEM));
    let marker = |slot: Option<usize>| {
        let i = &state.items[slot.expect("a marker")];
        (i.kind, i.shown, i.variant, i.position)
    };
    assert_eq!(
        marker(state.waypoint_items[0]),
        (3, true, 4, [10.0, 0.0, 20.0])
    );
    assert_eq!(
        marker(state.waypoint_items[1]),
        (3, true, 0, [10.0, 0.0, 20.0])
    );
    assert!(!marker(state.waypoint_items[2]).1);
    assert_eq!(
        marker(state.best_path_items[0]),
        (4, true, 1, [1.0, 2.0, 3.0])
    );
    assert_eq!(
        marker(state.best_path_items[1]),
        (4, true, 0, [4.0, 5.0, 6.0])
    );
    assert!(!marker(state.best_path_items[2]).1);
    assert_eq!(marker(state.best_path_items[2]).2, 2);
    assert_eq!(marker(state.best_path_items[3]).2, -1);
    // Nothing moved the second time.
    assert!(!state.refresh_waypoint_items(&mut ui, &input, SYSTEM));
    let diamond = state.items[state.waypoint_items[0].unwrap()]
        .mesh
        .as_deref()
        .unwrap()
        .user_floats()
        .unwrap()
        .get();
    assert_eq!(diamond[0], byte_to_unit(0xCE));
}

/// A draw host that keeps the instances it was given, their passes and
/// translations, and the window views.
#[derive(Default)]
struct Host {
    quads: QuadBatcher,
    meshes: Vec<(u32, MeshPass, Vector)>,
    views: Vec<Option<WindowView>>,
}

impl DrawHost for Host {
    fn quads(&mut self) -> &mut QuadBatcher {
        &mut self.quads
    }
    fn submit_mesh(&mut self, mesh: &dyn ControlMesh, pass: MeshPass) {
        self.meshes
            .push((mesh.engine_instance().unwrap(), pass, mesh.position()));
    }
    fn window_view(&mut self, view: Option<WindowView>) {
        self.views.push(view);
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// `Update`'s `ScreenRect`: the frame's corners through the Win3D camera,
/// floored; the map's camera has its planes and half angle.
#[test]
fn the_maps_camera_is_fitted_to_the_frame_on_the_screen() {
    let (ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    state.update_camera(&ui.camera);
    let near = ui
        .camera
        .project(Vector::new(-0.229, 0.282, -1.25))
        .unwrap();
    let view = state.view.expect("a view");
    assert_eq!(view.rect[0], near.0.floor() as i32);
    assert_eq!(view.rect[1], near.1.floor() as i32);
    assert!(
        view.rect[2] > view.rect[0] && view.rect[3] > view.rect[1],
        "{view:?}"
    );
    assert_eq!(view.fov, WindowFov::HalfX(ui.camera.half_fov_x_deg));
    assert_eq!(
        (view.z_near, view.z_far),
        (ui.camera.z_near, ui.camera.z_far)
    );
}

/// PT249: `DrawLabels` in a transition. A zoom takes the names along with
/// their objects from its first frame; a switch of the view fades them, out
/// of the view that goes and into the system view that comes.
#[test]
fn the_names_go_with_a_zoom_and_fade_with_a_switch() {
    let (mut ui, _) = ui_with(&[]);
    let _ = crate::test_fonts::paged_text(&mut ui);
    let mut state = MapState::default();
    state.build_system_items(&mut ui, &input(), false);
    let planet = state.items.iter().position(|i| i.item_type == 2);
    let planet = &mut state.items[planet.expect("the planet")];
    planet.strid_name = 10;
    planet.position = [28_000.0, 0.0, 0.0];
    state.zoom_scale = 2.0;
    // The name's place and its colour's alpha.
    let mut drawn = |towards: i32, ease: f32, transition: bool| {
        state.transition_view = towards;
        state.transition_ease = ease;
        state.draw_labels(&mut ui, &mut Host::default(), 0, 1, transition);
        let [rect] = state.label_rects[..] else {
            panic!("one name");
        };
        let colour = ui.fonts.as_ref().expect("fonts").atlas.draw_color;
        (rect.x, colour.to_le_bytes()[3])
    };
    let near = |a: (f32, u8), b: (f32, u8)| {
        assert!((a.0 - b.0).abs() < 1e-6 && a.1 == b.1, "{a:?}, {b:?}");
    };
    near(drawn(0, 0.0, false), (0.05, 0xff));
    near(drawn(2, 0.25, true), (0.1, 0xff));
    near(drawn(0, 0.8, true), (0.05, 50));
    near(drawn(1, 0.4, true), (0.05, 152));
}

/// `DrawGroupMarkers`: a member where the player is has the green marker at
/// the player's place, of the player's marker's size, in the zones' plane.
#[test]
fn a_group_member_is_drawn_at_its_place() {
    let (mut ui, loads) = ui_with(&[]);
    let mut state = MapState::default();
    let input = input();
    state.build_system_items(&mut ui, &input, false);
    let place = PlayerPlace {
        last_position: Vector::new(4000.0, 0.0, -9000.0),
        last_orientation: Matrix::IDENTITY,
        ..PlayerPlace::default()
    };
    state.add_player_marker(&mut ui, &input, &place, 1, SYSTEM);
    state.zoom_scale = 3.0;
    state.place_items(&mut ui, &|_| 0, false);
    let mut host = Host::default();
    state.draw_group(&mut host, false);
    assert!(host.meshes.is_empty(), "nobody in this system");
    let member = crate::neuronet::navmap::GroupMember {
        position: [4000.0, 0.0, -9000.0],
        ..Default::default()
    };
    state.set_group(&mut ui, vec![member]);
    state.draw_group(&mut host, false);
    let path = loads.borrow().last().unwrap().0.clone();
    assert!(path.ends_with(b"NAV_playership.3db"), "{path:?}");
    let [(_, pass, marker)] = &host.meshes[..] else {
        panic!("one marker: {}", host.meshes.len());
    };
    assert_eq!(*pass, MeshPass::Render { flags: ITEM_FLAGS });
    let player = &state.items[state.player_item.unwrap()];
    let player = player.mesh.as_deref().unwrap().transform();
    let drawn = state.group_marker.as_deref().unwrap().transform();
    let (p, m) = (player.translation, *marker);
    assert_eq!(m, drawn.translation);
    assert!((p.x - m.x).abs() < 1e-6 && (p.y - m.y).abs() < 1e-6);
    assert!((m.z + 0.55).abs() < 1e-6);
    // The player's marker is turned by its heading.
    let [x, y] = [0, 1].map(|i| f64::from(player.rotation.m[i][0]));
    let ratio = f64::from(drawn.rotation.m[0][0]) / x.hypot(y);
    assert!((ratio - 1.0).abs() < 1e-5, "{ratio}");
    let mesh = state.group_marker.as_deref().unwrap();
    let green = mesh.user_floats().unwrap().get();
    assert!((green[1] - 191.0 / 255.0).abs() < 1e-6, "{green:?}");
}

/// `Draw`'s map block: under the map's camera, the system view's zoomed
/// map, then the shown items large enough to draw; once drawn, the blink
/// hides the player's marker, a numbered marker draws its digit at its
/// place and a plain one at 0.4 of its size.
#[test]
fn the_map_draws_its_mesh_then_its_markers_under_its_camera() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    state.load_resources(&mut ui);
    let mut input = input();
    input.waypoints = vec![NavMapWaypoint {
        auto_id: 7,
        position: Vector::new(10.0, 0.0, 20.0),
        system: SYSTEM,
        system_name_ids: None,
        object_id: 0,
    }];
    state.build_system_items(&mut ui, &input, false);
    state.add_player_marker(&mut ui, &input, &PlayerPlace::default(), 1, SYSTEM);
    state.refresh_waypoint_items(&mut ui, &input, SYSTEM);
    state.place_items(&mut ui, &|_| 0, false);
    state.update_camera(&ui.camera);

    let mut host = Host::default();
    state.draw(&mut ui, &mut host, 0, 1, false, false, 0);
    assert_eq!(host.views.len(), 2);
    assert!(host.views[0].is_some() && host.views[1].is_none());
    let instances: Vec<(u32, MeshPass)> = host.meshes.iter().map(|m| (m.0, m.1)).collect();
    let item = MeshPass::Render { flags: ITEM_FLAGS };
    // The zoomed map (instance 0), the planet, the sun, the player and
    // the waypoint (ring a is too small to draw: 100).
    assert_eq!(instances[0], (0, MeshPass::Render { flags: MAP_FLAGS }));
    assert_eq!(
        &instances[1..],
        [(3, item), (4, item), (6, item), (17, item)]
    );

    // Drawn once and blinking: no player; the waypoint with its digit 7.
    state.blink = true;
    let mut host = Host::default();
    state.draw(&mut ui, &mut host, 0, 1, false, true, 0);
    let instances: Vec<u32> = host.meshes.iter().map(|m| m.0).collect();
    assert_eq!(instances, [0, 3, 4, 17, 7 + 7]);
    let marker = host.meshes[3].2;
    assert_eq!(host.meshes[4].2, marker);

    // A plain marker (no number) at 0.4 of its size, then put back.
    let slot = state.waypoint_items[0].unwrap();
    state.items[slot].variant = 0;
    let before = state.items[slot].mesh.as_deref().unwrap().transform();
    let mut host = Host::default();
    state.draw(&mut ui, &mut host, 0, 1, false, true, 0);
    assert_eq!(host.meshes.last().unwrap().0, 17);
    assert_eq!(
        state.items[slot].mesh.as_deref().unwrap().transform(),
        before
    );

    // Without the map markers' option, only the map.
    let mut host = Host::default();
    struct NoMarkers(Host);
    impl DrawHost for NoMarkers {
        fn quads(&mut self) -> &mut QuadBatcher {
            self.0.quads()
        }
        fn submit_mesh(&mut self, mesh: &dyn ControlMesh, pass: MeshPass) {
            self.0.submit_mesh(mesh, pass);
        }
        fn game_option(&self, index: u32) -> i32 {
            i32::from(index != OPT_MAP_MARKERS)
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }
    let mut no = NoMarkers(std::mem::take(&mut host));
    state.draw(&mut ui, &mut no, 0, 1, false, true, 0);
    assert_eq!(no.0.meshes.len(), 1);
}

/// PT209: mode 4 draws the legend over the flat map, loaded on its first
/// draw and stretched there; the base list's mode draws the flat map alone.
#[test]
fn the_legend_lies_over_the_flat_map() {
    let (mut ui, loads) = ui_with(&[]);
    let mut state = MapState {
        mesh_position: [0.1, 0.2, -0.7],
        ..MapState::default()
    };
    state.load_resources(&mut ui);
    state.update_camera(&ui.camera);
    let mut drawn = |mode: i32| {
        let mut host = Host::default();
        state.draw(&mut ui, &mut host, mode, 1, false, true, 0);
        let meshes: Vec<(u32, MeshPass)> = host.meshes.iter().map(|m| (m.0, m.1)).collect();
        meshes
    };
    let map = MeshPass::Render { flags: MAP_FLAGS };
    assert_eq!(drawn(7), [(0, map)]);
    assert_eq!(loads.borrow().len(), 3, "no legend yet");
    assert_eq!(drawn(4), [(0, map), (3, map)]);
    assert_eq!(drawn(4), [(0, map), (3, map)]);
    assert_eq!(loads.borrow().len(), 4, "loaded once");
    assert!(loads.borrow()[3].0.ends_with(b"NAV_legend.3db"));
    let t = state.legend.as_deref().unwrap().transform();
    assert_eq!(t.translation, Vector::new(0.1, 0.2, -0.7));
    assert_eq!((t.rotation.m[0][0], t.rotation.m[1][1]), (1.175, 1.5));
}

fn universe() -> crate::neuronet::navmap::NavMapUniverse {
    use crate::neuronet::navmap::{NavMapUniverse, NavMapUniverseSystem};
    let system = |id: u32, pos: [f32; 2], connections: Vec<(u32, u32, u8)>| NavMapUniverseSystem {
        id,
        pos,
        visit: 1,
        ids_info: 0,
        strid_name: 100 + i32::try_from(id).unwrap(),
        hidden: false,
        connections,
    };
    NavMapUniverse {
        systems: vec![
            // 1 and 2 join both ways; 1's gate to 3 is unvisited.
            system(1, [7.5, 7.5], vec![(2, 0x10, 1), (3, 0x11, 0)]),
            system(2, [15.0, 7.5], vec![(1, 0x20, 1)]),
            system(3, [0.0, 0.0], vec![(1, 0x30, 0)]),
        ],
    }
}

/// `BuildUniverseItems` makes a star per system at its position scaled to
/// the map, its radius 3000 plus the first `rand()`'s share; the jump
/// links join the stars a visited connection joins, once, both ways, of
/// kind 2 with both ends on the best path.
#[test]
fn the_universe_has_a_star_per_system_and_links_its_visited_connections() {
    let (mut ui, loads) = ui_with(&[]);
    let mut state = MapState::default();
    let universe = universe();
    // The visit map: each system, then each connection object.
    let visits = [0u8; 7];
    let on_path = |system: u32| (system == 1 || system == 2, system == 1);
    state.build_universe_items(&mut ui, &universe, &visits, &on_path);
    assert_eq!(state.items.len(), 3);
    assert!(
        loads
            .borrow()
            .iter()
            .all(|(path, _)| path.ends_with(b"SpaceObjects\\NAV_star.3db"))
    );
    let star = &state.items[0];
    assert_eq!((star.kind, star.item_type, star.system), (0, 4, 1));
    // rand() from seed 1 is 41: 41 * 2000 / 32768 = 2.
    assert_eq!(star.size, 3002.0);
    assert_eq!(star.rest_size, 3002.0);
    let scale = f64::from(f32::from_bits(0x3d88_8889));
    let x = (7.5 * scale * 200_000.0 - 100_000.0) as f32;
    let scaled_y = (7.5 * scale) as f32;
    let z = (f64::from(scaled_y) * 200_000.0 - 100_000.0 + 5000.0) as f32;
    assert_eq!(star.position, [x, 0.0, z]);
    assert_eq!(
        (state.map_extent_x, state.map_extent_z, state.system_scale),
        (112_000.0, 112_000.0, 1.0)
    );
    assert_eq!(
        state.jump_links,
        [universe::JumpLink {
            from: 0,
            to: 1,
            both_ways: true,
            kind: 2,
        }]
    );
}

/// A link on the player's waypoints but not the best path is kind 1, and
/// one on neither is kind 0.
#[test]
fn a_jump_link_off_the_best_path_is_a_waypoint_link_or_a_plain_one() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    let universe = universe();
    state.build_universe_items(&mut ui, &universe, &[0; 7], &|s| (s == 1, s == 1 || s == 2));
    assert_eq!(state.jump_links[0].kind, 1);
    let mut state = MapState::default();
    state.build_universe_items(&mut ui, &universe, &[0; 7], &|_| (false, false));
    assert_eq!(state.jump_links[0].kind, 0);
}

/// A star the visit map has not seen and whose own visit is 0 is hidden
/// and links nowhere.
#[test]
fn an_unvisited_star_is_hidden() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    let mut universe = universe();
    universe.systems[1].visit = 0;
    state.build_universe_items(&mut ui, &universe, &[0; 7], &|_| (false, false));
    assert!(!state.items[1].shown);
    assert!(state.jump_links.is_empty());
    // The visit map's bit shows it again.
    let mut state = MapState::default();
    state.build_universe_items(&mut ui, &universe, &[0, 1, 0, 0, 0, 0, 0], &|_| {
        (false, false)
    });
    assert!(state.items[1].shown);
    assert_eq!(state.jump_links.len(), 1);
}

/// `AnimateItems` sizes a shown star by its phase's triangle wave and
/// tints it by its variant.
#[test]
fn a_star_pulses_by_its_phase() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    state.build_universe_items(&mut ui, &universe(), &[0; 7], &|_| (false, false));
    let star = &mut state.items[0];
    star.pulse_phase = 0.25;
    star.pulse_rate = 0.0;
    star.variant = 0;
    state.pulse_index = -1;
    state.pulse_timer = 10.0;
    state.animate_items(0.0);
    let star = &state.items[0];
    // The wave 0.5: 500 over the rest size; level 32, tint 223.
    assert_eq!(star.size, star.rest_size + 500.0);
    let f = star.mesh.as_deref().unwrap().user_floats().unwrap().get();
    let tint = byte_to_unit(223);
    assert_eq!(
        [f[0], f[1], f[2], f[4]],
        [1.0, tint, tint, byte_to_unit(0xff)]
    );
}

/// The drag moves the pan by twice the cursor's move over the frame's
/// pixels times half the zoomed frame, and stops at half the map.
#[test]
fn the_drag_pans_within_half_the_map() {
    let mut state = MapState {
        screen_rect_size: [400.0, 400.0, 0.0],
        zoom_scale: 2.0,
        ..MapState::default()
    };
    state.drag(100, -100);
    // 100 * 2 / 400 = 0.5 of 0.468 / 4.
    let step = (0.5 * f64::from((0.468f64 / 4.0) as f32)) as f32;
    assert_eq!(state.pan_offset, [step, -step, 0.0]);
    state.drag(100_000, 100_000);
    assert_eq!(state.pan_offset, [0.234, 0.234, 0.0]);
}

fn shade_zone(
    shape: game_sim::data::zone::ZoneShape,
    population: bool,
    path_label: bool,
) -> game_sim::data::zone::Zone {
    let mut z = game_sim::data::zone::Zone::new(SYSTEM);
    z.shape = shape;
    z.size = Vector::new(10_000.0, 20_000.0, 10_000.0);
    z.visit = 1 | 4;
    z.path_label = path_label;
    if population {
        z.population = vec![(7, 1.0)];
    }
    z
}

fn shade_input(
    zones: Vec<game_sim::data::zone::Zone>,
    feels: Vec<f32>,
    mode: i32,
    zone_filter: i32,
) -> shading::ShadeInput {
    let visits = vec![0; zones.len()];
    shading::ShadeInput {
        zones: Rc::new(crate::neuronet::navmap::NavMapZones {
            system: SYSTEM,
            zones,
            tree: game_sim::data::spatial::SpatialPartition::Bsp(
                game_sim::data::spatial::BspPartition::default(),
            ),
        }),
        visits,
        feels,
        filter_mode: mode,
        zone_filter,
        mission_zones: Vec::new(),
        show_all: false,
        frame_time: 0.0,
    }
}

/// The political filter shades a populated zone without a path label in
/// its feeling's colour at full alpha: a sphere as a 16-point fan round its
/// centre; the hostile sub-filter keeps only the hostile zones.
#[test]
fn the_political_filter_shades_the_populated_zones_by_feeling() {
    use game_sim::data::zone::ZoneShape;
    let mut state = MapState::default();
    let zones = vec![
        shade_zone(ZoneShape::Sphere, true, false),
        shade_zone(ZoneShape::Sphere, true, true),
        shade_zone(ZoneShape::Sphere, false, false),
        shade_zone(ZoneShape::Sphere, true, false),
    ];
    let input = shade_input(zones, vec![-0.8, -0.8, -0.8, 0.0], 1, 1);
    assert!(state.build_zone_shading(&input, 1, false));
    assert_eq!(state.shade.vertices.len(), 17, "one zone kept");
    assert_eq!(state.shade.indices.len(), 48);
    let red = 0xff1d_1dbfu32.to_le_bytes();
    assert!(state.shade.vertices.iter().all(|&(_, c)| c == red));
    assert_eq!(&state.shade.indices[..3], &[0, 1, 16]);
    assert_eq!(&state.shade.indices[45..], &[15, 0, 16]);
    // The same view within the second keeps the triangles.
    assert!(!state.build_zone_shading(&input, 1, false));
    // The "all" sub-filter keeps the neither-hostile-nor-friendly zone.
    let input = shade_input(
        vec![
            shade_zone(ZoneShape::Sphere, true, false),
            shade_zone(ZoneShape::Sphere, true, false),
        ],
        vec![-0.8, 0.0],
        1,
        0,
    );
    let mut state = MapState::default();
    assert!(state.build_zone_shading(&input, 1, false));
    assert_eq!(state.shade.vertices.len(), 17);
    assert!(state.shade.vertices.iter().all(|&(_, c)| c == [0xff; 4]));
}

/// The mineable filter shades the zones with visit bit 2 in amber at half
/// alpha; a box is its top's two triangles, a cylinder its side and caps.
#[test]
fn the_mineable_filter_shades_boxes_and_cylinders_in_amber() {
    use game_sim::data::zone::ZoneShape;
    let mut state = MapState::default();
    let input = shade_input(
        vec![
            shade_zone(ZoneShape::Box, false, false),
            shade_zone(ZoneShape::Cylinder, false, false),
        ],
        vec![0.0, 0.0],
        5,
        0,
    );
    assert!(state.build_zone_shading(&input, 1, false));
    assert_eq!(state.shade.vertices.len(), 4 + 38);
    assert_eq!(state.shade.indices.len(), 6 + 6 + 48 + 48);
    let mut amber = neuron_client::ui::pulse::palette::AMBER.to_le_bytes();
    amber[3] = 0x7f;
    assert!(state.shade.vertices.iter().all(|&(_, c)| c == amber));
    assert_eq!(&state.shade.indices[..6], &[0, 1, 2, 0, 2, 3]);
}

/// The mission filter shades the populated mission zones, at half alpha.
#[test]
fn the_mission_filter_shades_the_mission_zones() {
    use game_sim::data::zone::ZoneShape;
    let mut state = MapState::default();
    let mut mission = shade_zone(ZoneShape::Sphere, true, false);
    mission.nickname = 0x99;
    let mut input = shade_input(
        vec![mission, shade_zone(ZoneShape::Sphere, true, false)],
        vec![0.0, 0.0],
        3,
        0,
    );
    input.mission_zones = vec![0x99];
    assert!(state.build_zone_shading(&input, 1, false));
    assert_eq!(state.shade.vertices.len(), 17, "only the mission zone");
    assert!(
        state
            .shade
            .vertices
            .iter()
            .all(|&(_, c)| c == [0xff, 0xff, 0xff, 0x7f])
    );
}

fn terrain_zone(props: u32, visit: u8) -> game_sim::data::zone::Zone {
    let mut z = shade_zone(game_sim::data::zone::ZoneShape::Sphere, false, false);
    z.property_flags = props;
    z.visit = visit;
    z
}

/// Visited terrain zones become fans of 32 triangles round their centres,
/// in the map zones' order (the nebula first), one patch per run of a
/// shape: the nebula's in its fog colour brightened by 1.5 and clamped,
/// the asteroid fields' white; an unvisited zone, or one without a
/// terrain bit, makes none.
#[test]
fn visited_terrain_zones_make_patches_by_shape() {
    let mut nebula = terrain_zone(0x8000, 1);
    nebula.fog_color = Vector::new(0.5, 0.8, 0.2);
    let input = shade_input(
        vec![
            terrain_zone(0x40, 1),
            nebula,
            terrain_zone(0x40, 0),
            terrain_zone(0x20, 1),
            terrain_zone(0x40 | 0x80, 1),
        ],
        Vec::new(),
        0,
        0,
    );
    let mut state = MapState {
        map_zones: build_map_zones(&input.zones),
        ..MapState::default()
    };
    assert!(state.build_terrain_patches(&input, [true; 9], 1, false));
    let t = &state.terrain;
    assert_eq!(t.vertices.len(), 3 * 33);
    assert_eq!(t.indices.len(), 3 * 0x60);
    assert_eq!(
        t.patches,
        [
            terrain::Patch {
                shape: 2,
                first_index: 0,
                index_count: 0x60
            },
            terrain::Patch {
                shape: 0,
                first_index: 0x60,
                index_count: 0xc0
            },
        ]
    );
    assert!(
        t.vertices[..33]
            .iter()
            .all(|v| v.rgba == [191, 255, 76, 255])
    );
    assert!(t.vertices[33..].iter().all(|v| v.rgba == [255; 4]));
    assert_eq!(&t.indices[..3], &[0, 1, 32]);
    assert_eq!(&t.indices[0x5d..0x60], &[31, 0, 32]);
    assert_eq!(&t.indices[0x60..0x63], &[33, 34, 65]);
    assert_eq!(t.vertices[32].uv, [0.5, 0.5]);
    // The timer starts at 1 and the count at 0, so the next frame
    // recounts and rebuilds once; then the patches stand.
    assert!(state.build_terrain_patches(&input, [true; 9], 1, false));
    assert!(!state.build_terrain_patches(&input, [true; 9], 1, false));
    // A shape the textures file lacks makes no patch.
    let mut state = MapState {
        map_zones: build_map_zones(&input.zones),
        ..MapState::default()
    };
    let mut shown = [true; 9];
    shown[0] = false;
    assert!(state.build_terrain_patches(&input, shown, 1, false));
    assert_eq!(state.terrain.patches.len(), 1);
    assert_eq!(state.terrain.vertices.len(), 33);
}

/// An exclusion zone is black and unjittered, its centre on the zone's
/// place; another zone's outline and centre move by bits of their x. The
/// zoomed view's patches are faint, a transition's fade with the zoom.
#[test]
fn exclusion_zones_are_black_and_the_others_jittered() {
    let input = shade_input(
        vec![terrain_zone(0x1_0000, 1), terrain_zone(0x80, 1)],
        Vec::new(),
        0,
        0,
    );
    let mut state = MapState {
        map_zones: build_map_zones(&input.zones),
        ..MapState::default()
    };
    assert_eq!(state.map_zones, [1, 0]);
    assert!(state.build_terrain_patches(&input, [true; 9], 2, false));
    let t = &state.terrain;
    let (debris, exclusion) = (&t.vertices[..33], &t.vertices[33..]);
    assert!(exclusion.iter().all(|v| v.rgba == [0, 0, 0, 0x56]));
    assert!(debris.iter().all(|v| v.rgba == [255, 255, 255, 0x56]));
    assert_eq!(exclusion[32].pos[..2], [0.0, 0.0]);
    // The centre's x 0 moves by (0 - 0x80) << 5 map units: 4096 of the
    // 224000 across 0.468.
    let moved = (-4096.0f64 / 224_000.0 * 0.468) as f32;
    assert!((debris[32].pos[0] - moved).abs() < 1e-6, "{:?}", debris[32]);
    // A transition at zoom 2: 191 / 2 + 64.
    let mut state = MapState {
        zoom_scale: 2.0,
        map_zones: build_map_zones(&input.zones),
        ..MapState::default()
    };
    assert!(state.build_terrain_patches(&input, [true; 9], 1, true));
    assert!(state.terrain.vertices.iter().all(|v| v.rgba[3] == 159));
}

/// The route lines join the player's marker to the first shown waypoint
/// (only in the player's system) and each pair of shown neighbours; the
/// best path's first leg needs no system test. A hidden marker breaks
/// its two legs, and markers past the count make none.
#[test]
fn the_route_lines_join_the_shown_markers_in_turn() {
    let (mut ui, _) = ui_with(&[]);
    let mut state = MapState::default();
    state.load_resources(&mut ui);
    let player = state.add_marker(&mut ui, 2).expect("player");
    state.player_item = Some(player);
    let mut marker = |state: &mut MapState, kind| {
        let i = state.add_marker(&mut ui, kind).expect("marker");
        state.items[i].shown = true;
        i
    };
    let w: Vec<usize> = (0..4).map(|_| marker(&mut state, 3)).collect();
    let b: Vec<usize> = (0..2).map(|_| marker(&mut state, 4)).collect();
    for (slot, &i) in w.iter().enumerate() {
        state.waypoint_items[slot] = Some(i);
    }
    for (slot, &i) in b.iter().enumerate() {
        state.best_path_items[slot] = Some(i);
    }
    state.items[w[1]].shown = false;
    let input = routes::RouteInput {
        waypoints: 3,
        best_path: 2,
        player_system_shown: true,
    };
    assert_eq!(state.route_legs(&input, false), [(player, w[0])]);
    assert_eq!(
        state.route_legs(&input, true),
        [(player, b[0]), (b[0], b[1])]
    );
    state.items[w[1]].shown = true;
    let elsewhere = routes::RouteInput {
        player_system_shown: false,
        ..input
    };
    assert_eq!(
        state.route_legs(&elsewhere, false),
        [(w[0], w[1]), (w[1], w[2])]
    );
    assert_eq!(state.route_legs(&elsewhere, true)[0], (player, b[0]));
    let none = routes::RouteInput::default();
    assert!(state.route_legs(&none, false).is_empty());
}

/// A textured band: the band's corners with u 0.5 on the line and 1 at
/// the edges, v 0 at the start and 1 at the end.
#[test]
fn a_route_band_carries_its_texture_coordinates() {
    let band = routes::textured_band([0.0; 3], [0.0, 1.0, 0.0], [1; 4], [2; 4], 0.0035);
    assert_eq!(band.len(), 12);
    let uvs: Vec<[f32; 2]> = band.iter().map(|v| v.uv).collect();
    assert_eq!(uvs[..6], uvs[6..]);
    assert_eq!(
        uvs[..6],
        [
            [0.5, 0.0],
            [1.0, 0.0],
            [0.5, 1.0],
            [0.5, 1.0],
            [1.0, 1.0],
            [1.0, 0.0]
        ]
    );
    assert_eq!((band[0].rgba, band[1].rgba), ([1; 4], [2; 4]));
}
