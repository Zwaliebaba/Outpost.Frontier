//! The target view's camera and sub-target pick (`SetupViewCamera`,
//! `PickSubTarget`), and the update's clear of a cloaked or far target.

use game_sim::object::{ObjHandle, World};
use neuron_client::ui::tree::QuadHost;
use neuron_client::ui::widescreen::Surface;
use neuron_core::math::{Matrix, Transform};

use super::pick::{PartSphere, PickPart, SpherePick, pick_parts, ray_sphere_closest};
use super::view_camera::ViewGeometry;
use super::*;

const FRAME: f64 = 1.0 / 30.0;

/// The client's answers in flight: the player's ship is there.
struct InFlight;
impl neuron_client::ui::services::UiServices for InFlight {
    fn player_ship(&mut self) -> bool {
        true
    }
}

fn sphere(center: [f32; 3], radius: f32) -> PartSphere {
    PartSphere {
        radius,
        center: Vector::new(center[0], center[1], center[2]),
        transform: Transform::IDENTITY,
    }
}

fn part(sub_id: u16, ids: u32, count: i32, spheres: Vec<PartSphere>) -> PickPart {
    PickPart {
        sub_id,
        ids,
        count,
        spheres,
    }
}

/// `PickSubTarget` of the panel `id`.
pub(super) fn pick_at(ui: &mut Ui, id: NodeId) -> Option<tool_tip::SubTargetPick> {
    let mut out = None;
    ui.with_widget(id, false, |w, ui| {
        out = w
            .as_any()
            .downcast_ref::<HudTarget>()
            .and_then(|t| t.pick_sub_target(ui, id));
        true
    });
    out
}

const DOWN_Z: (Vector, Vector) = (Vector::new(0.0, 0.0, 100.0), Vector::new(0.0, 0.0, 99.0));

#[test]
fn the_ray_meets_a_sphere_in_front_and_passes_one_to_the_side() {
    let (from, to) = DOWN_Z;
    let pick = SpherePick::setup(from, to);
    assert_eq!(pick.dir, Vector::new(0.0, 0.0, -1.0));
    // Just off the axis: the ray point inside, moved to the surface.
    let (cosine, ray, surface) =
        ray_sphere_closest(pick.origin, pick.dir, &sphere([0.5, 0.0, 0.0], 5.0));
    assert!(cosine > 0.99);
    assert_eq!(ray, surface);
    assert_eq!(surface, Vector::new(-4.5, 0.0, 0.0));
    // Through the centre itself the surface point is 0 * inf: NaN, and
    // the slack test fails on it, as in the reference.
    let mut through = pick;
    let (_, _, surface) = ray_sphere_closest(pick.origin, pick.dir, &sphere([0.0; 3], 5.0));
    assert!(surface.x.is_nan());
    assert!(!through.test(&[sphere([0.0; 3], 5.0)], pick::SUB_TARGET_PICK_SLACK));
    // 50 to the side: the nearest ray point is 45 from the surface.
    let side = sphere([50.0, 0.0, 0.0], 5.0);
    let (cosine, ray, surface) = ray_sphere_closest(pick.origin, pick.dir, &side);
    assert!(cosine > 0.5);
    assert_eq!(ray, Vector::new(0.0, 0.0, 0.0));
    assert_eq!(surface, Vector::new(45.0, 0.0, 0.0));
    let mut pick = pick;
    assert!(!pick.test(&[side], pick::SUB_TARGET_PICK_SLACK));
    assert_eq!(pick.hit_count, 0);
    // Within the slack of the surface it hits.
    assert!(pick.test(&[sphere([5.3, 0.0, 0.0], 5.0)], pick::SUB_TARGET_PICK_SLACK));
    assert_eq!(pick.hit_count, 1);
}

#[test]
fn the_pick_answers_the_part_nearest_the_ray_and_nothing_on_a_miss() {
    let (from, to) = DOWN_Z;
    let ahead = part(1, 0x100, 1, vec![sphere([0.1, 0.0, 0.0], 5.0)]);
    let aside = part(2, 0x200, 1, vec![sphere([3.0, 0.0, 0.0], 5.0)]);
    // Either order: the part straight along the ray.
    for parts in [
        vec![ahead.clone(), aside.clone()],
        vec![aside.clone(), ahead.clone()],
    ] {
        let got = pick_parts(&parts, from, to);
        assert_eq!((got.sub_id, got.ids, got.count), (1, 0x100, 1));
    }
    // A part's subtree: any of its spheres hits for it.
    let launcher = part(
        3,
        0x300,
        12,
        vec![sphere([40.0, 0.0, 0.0], 1.0), sphere([0.0, 0.05, 0.0], 2.0)],
    );
    let got = pick_parts(&[aside.clone(), launcher], from, to);
    assert_eq!((got.sub_id, got.ids, got.count), (3, 0x300, 12));
    // A ray past every part names nothing.
    let away = (Vector::new(60.0, 0.0, 100.0), Vector::new(60.0, 0.0, 99.0));
    let got = pick_parts(&[ahead, aside], away.0, away.1);
    assert_eq!(got, tool_tip::SubTargetPick::default());
}

/// A panel in flight with the cursor drawn, viewing a `CEqObj` at the
/// origin with one part (id 0x22, a sphere of radius 0.5 just off its
/// centre) seen from the
/// player's ship at z 100, opened on the target view (mode 1).
const PART_AT: [f32; 3] = [0.13, 0.07, 0.0];

fn open_on_view() -> (Ui, NodeId) {
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.services = Box::new(InFlight);
    ui.cursor_drawn = true;
    let mut reader = IniReader::new();
    let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
    let view = TargetView {
        id: 7,
        caption: super::super::caption::CaptionObject {
            eq_obj: true,
            ..Default::default()
        },
        geometry: ViewGeometry {
            transform: Transform::IDENTITY,
            ship_transform: Some(Transform::new(
                Matrix::IDENTITY,
                Vector::new(0.0, 0.0, 100.0),
            )),
            bounds: Some((Vector::ZERO, 5.0)),
            parts: vec![part(0x22, 0x1234, 1, vec![sphere(PART_AT, 0.5)])],
            ..ViewGeometry::default()
        },
        ..TargetView::default()
    };
    set_player_target(&mut ui, id, Some(Some(view)));
    let gates = crate::hud::EventGates {
        mouse_pick_blocked: false,
        player_ship: true,
        key_down: true,
        wheel: 0,
        strafe_held: [false; 4],
    };
    assert!(ui.with_widget(id, false, |w, ui| {
        w.as_any_mut()
            .downcast_mut::<HudTarget>()
            .is_some_and(|t| t.on_event(ui, 0x58, gates))
    }));
    for _ in 0..30 {
        ui.update_all(FRAME);
    }
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert!(t.expanded && t.mode == 1 && t.view_id == Some(7));
    assert_eq!((t.view_center, t.view_radius), (Vector::ZERO, 5.0));
    (ui, id)
}

#[test]
fn the_view_s_draw_points_the_camera_and_enables_the_pick() {
    let (mut ui, id) = open_on_view();
    // Before the draw the pick answers nothing.
    let pick = pick_at(&mut ui, id);
    assert_eq!(pick, None);
    ui.draw_all(&mut QuadHost::default());
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert!(t.sub_target_pick_enabled);
    // From the ship's side, 5 * 1.1 / tan(35) from the object's centre.
    let camera = t.view_camera;
    assert_eq!(camera.world, Matrix::IDENTITY);
    let distance = view_camera::inv_tan_half_fov() * 5.0 * 1.1;
    assert!((camera.world_pos.z - distance).abs() < 1e-4);
    assert_eq!((camera.world_pos.x, camera.world_pos.y), (0.0, 0.0));
    assert_eq!(camera.half_fov_x_deg, view_camera::VIEW_HALF_FOV_X);
    // Its viewport lies within the panel's hit box on screen.
    let [l, t0, r, b] = camera.viewport;
    assert!(l < r && t0 < b && l > 0 && b < 768);
}

#[test]
fn the_cursor_over_a_part_names_it_and_a_press_picks_it() {
    let (mut ui, id) = open_on_view();
    ui.draw_all(&mut QuadHost::default());
    // The cursor on the part's centre as the view camera shows it.
    let camera = ui.widget::<HudTarget>(id).unwrap().view_camera;
    let (x, y, _) = camera
        .project(Vector::new(PART_AT[0], PART_AT[1], PART_AT[2]))
        .unwrap();
    #[allow(clippy::cast_possible_truncation)]
    let cursor = (x as i32, y as i32);
    ui.cursor = cursor;
    let pick = pick_at(&mut ui, id);
    assert_eq!(
        pick,
        Some(tool_tip::SubTargetPick {
            sub_id: 0x22,
            ids: 0x1234,
            count: 1
        })
    );
    // The update names it (the tool tip's key), the press picks it for
    // the client's command 0x1c.
    ui.update_all(FRAME);
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().sub_target_id, 0x22);
    assert!(ui.with_widget(id, false, |w, ui| {
        w.mouse_event(ui, id, MouseButton::LEFT_DOWN)
    }));
    assert_eq!(
        ui.widget::<HudTarget>(id).unwrap().pending_sub_target,
        Some((7, 0x22))
    );
    // The cursor away from the part: nothing is named.
    ui.cursor = (cursor.0 + 30, cursor.1);
    ui.update_all(FRAME);
    assert_eq!(
        ui.widget::<HudTarget>(id).unwrap().sub_target_id,
        SUBOBJ_ID_NONE
    );
    // Without the drawn cursor the pick is blocked.
    ui.cursor = cursor;
    ui.cursor_drawn = false;
    let pick = pick_at(&mut ui, id);
    assert_eq!(pick, None);
}

#[test]
fn another_mode_or_no_wires_leaves_the_pick_off() {
    let (mut ui, id) = open_on_view();
    ui.widget_mut::<HudTarget>(id).unwrap().mode = 0;
    ui.draw_all(&mut QuadHost::default());
    assert!(!ui.widget::<HudTarget>(id).unwrap().sub_target_pick_enabled);
    // Mode 1 with option 0xb (`SHIP WIRES`) off.
    struct NoWires;
    impl neuron_client::ui::services::UiServices for NoWires {
        fn player_ship(&mut self) -> bool {
            true
        }
        fn game_option(&mut self, index: u32) -> i32 {
            i32::from(index != 0x0b)
        }
    }
    ui.services = Box::new(NoWires);
    ui.widget_mut::<HudTarget>(id).unwrap().mode = 1;
    ui.draw_all(&mut QuadHost::default());
    assert!(!ui.widget::<HudTarget>(id).unwrap().sub_target_pick_enabled);
}

/// The ships' system and archetype of the formation tests.
const SYSTEM: u32 = 7;

fn ship_at(world: &mut World, id: u32, position: Vector) -> ObjHandle {
    let me = crate::player_behavior::formation_tests::ship(world, id);
    world.get_mut(me).unwrap().engine.position = position;
    me
}

fn view_of(world: &mut World, me: ObjHandle) -> Option<TargetView> {
    let mut names = super::super::target_view::SolarNames::default();
    super::super::target_view::read(
        world,
        me,
        SYSTEM,
        &mut names,
        crate::hud::known::Known::default(),
    )
}

fn target(world: &mut World, me: ObjHandle, other: ObjHandle) {
    let _ = crate::player_target::set_target(world, me, Some(other), SUBOBJ_ID_NONE);
}

/// `CShip::get_pilot_name`: the display name of the ship's vibe.
#[test]
fn the_information_window_names_a_ships_pilot() {
    let mut world = crate::player_behavior::formation_tests::world();
    let me = ship_at(&mut world, 1, Vector::ZERO);
    let other = ship_at(&mut world, 2, Vector::new(0.0, 0.0, 500.0));
    target(&mut world, me, other);
    let vibe = 77;
    world
        .get_mut(other)
        .unwrap()
        .as_equipped_mut()
        .unwrap()
        .vibe = vibe;
    let juni: Vec<u16> = "Juni".encode_utf16().collect();
    let none = game_sim::protocol::fmtstr::FmtStr::default();
    let vibes = world.vibes().0;
    vibes.ensure_exists(vibe);
    vibes.set_name(vibe, &none, &none, Some(&juni));
    let view = view_of(&mut world, me).unwrap();
    assert_eq!(view.info.pilot.as_deref(), Some(juni.as_slice()));
}

#[test]
fn the_view_reads_a_cloaked_or_far_target() {
    let mut world = crate::player_behavior::formation_tests::world();
    let me = ship_at(&mut world, 1, Vector::ZERO);
    let near = ship_at(&mut world, 2, Vector::new(6000.0, 0.0, 8000.0));
    let far = ship_at(&mut world, 3, Vector::new(6000.0, 0.0, 8000.1));
    target(&mut world, me, near);
    let view = view_of(&mut world, me).unwrap();
    // Exactly 10 km is not beyond it.
    assert!(!view.far && !view.cloaked);
    assert_eq!(
        view.geometry.ship_transform,
        Some(Transform::new(Matrix::IDENTITY, Vector::ZERO))
    );
    assert_eq!(
        view.geometry.transform.translation,
        Vector::new(6000.0, 0.0, 8000.0)
    );
    target(&mut world, me, far);
    assert!(view_of(&mut world, me).unwrap().far);
    target(&mut world, me, near);
    world
        .get_mut(near)
        .and_then(|o| o.as_equipped_mut())
        .unwrap()
        .cloak_percent = 1.0;
    let view = view_of(&mut world, me).unwrap();
    assert!(view.cloaked && !view.far);
}

fn apply(ui: &mut Ui, world: &mut World, me: ObjHandle) -> Vec<game_sim::protocol::ToServer> {
    let mut groups = crate::hud::weapon_groups::WeaponGroups::default();
    crate::hud::apply_commands(
        ui,
        world,
        Some(me),
        crate::hud::PlayerCommandState {
            groups: &mut groups,
            equipment: &[],
            ship_arch: 0,
            single_player: true,
            credits: 0,
            objects: None,
            fires: &mut Vec::new(),
            voices: &mut Vec::new(),
            toggles: &mut crate::hud::status::StatusToggles::default(),
            hud_request: &mut crate::hud::maneuver_input::HudRequestSlot::default(),
            panel_inputs: None,
        },
    )
}

fn ship_target(world: &World, me: ObjHandle) -> Option<ObjHandle> {
    world
        .inspect(me)
        .and_then(|i| i.ship)
        .and_then(|s| s.target)
}

#[test]
fn the_update_clears_a_lost_cloaked_or_far_target_and_keeps_a_near_one() {
    let mut world = crate::player_behavior::formation_tests::world();
    let me = ship_at(&mut world, 1, Vector::ZERO);
    let near = ship_at(&mut world, 2, Vector::new(0.0, 0.0, 9000.0));
    let far = ship_at(&mut world, 3, Vector::new(0.0, 0.0, 11000.0));
    let cloaked = ship_at(&mut world, 4, Vector::new(0.0, 0.0, 500.0));
    world
        .get_mut(cloaked)
        .and_then(|o| o.as_equipped_mut())
        .unwrap()
        .cloak_percent = 1.0;
    let mut ui = Ui::new(Surface::new(1024, 768));
    let mut reader = IniReader::new();
    let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
    // The panel opened (the first updates slide it open).
    set_player_target(&mut ui, id, Some(None));
    for _ in 0..30 {
        ui.update_all(FRAME);
    }
    // `SyncPlayerTarget`'s test: a near target without a client object.
    let ghost = ship_at(&mut world, 5, Vector::new(0.0, 0.0, 700.0));
    for (other, kept) in [(near, true), (far, false), (cloaked, false), (ghost, false)] {
        target(&mut world, me, other);
        let view = view_of(&mut world, me).map(|mut v| {
            v.lost = other == ghost;
            v
        });
        set_player_target(&mut ui, id, Some(view));
        ui.update_all(FRAME);
        let t = ui.widget::<HudTarget>(id).unwrap();
        let other_id = world.get(other).unwrap().simple.id;
        if kept {
            assert_eq!(t.pending_lost_clear, None);
            assert_eq!(t.view_id, Some(other_id));
        } else {
            // The panel drops the view at once.
            assert_eq!(t.pending_lost_clear, Some(other_id));
            assert_eq!(t.view_id, None);
        }
        // The client clears the ship's target after the update, with the
        // server's packet.
        let out = apply(&mut ui, &mut world, me);
        if kept {
            assert!(out.is_empty());
            assert_eq!(ship_target(&world, me), Some(other));
        } else {
            assert_eq!(out.len(), 1);
            assert!(matches!(
                &out[0],
                game_sim::protocol::ToServer::Common(game_sim::protocol::CommonMessage::SetTarget(
                    p
                )) if p.target_id == 0
            ));
            assert_eq!(ship_target(&world, me), None);
        }
    }
}

/// The comm button's hail (`IServer::Hail`): the player's ship, the view
/// object and the ship's system.
#[test]
fn a_hail_goes_to_the_server_with_the_ship_and_its_system() {
    let mut world = crate::player_behavior::formation_tests::world();
    let me = ship_at(&mut world, 1, Vector::ZERO);
    let mut ui = Ui::new(Surface::new(1024, 768));
    let mut reader = IniReader::new();
    let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
    ui.widget_mut::<HudTarget>(id).unwrap().pending_hail = Some(3);
    let system = world.get(me).unwrap().simple.system.unwrap();
    let out = apply(&mut ui, &mut world, me);
    assert_eq!(
        out,
        [game_sim::protocol::ToServer::Client(
            game_sim::protocol::ClientMessage::Hail(game_sim::protocol::to_server::Hail {
                field_00: 1,
                field_04: 3,
                field_08: system,
            })
        )]
    );
    assert!(apply(&mut ui, &mut world, me).is_empty());
}

#[test]
fn the_clear_waits_for_the_target_it_was_made_for() {
    let mut world = crate::player_behavior::formation_tests::world();
    let me = ship_at(&mut world, 1, Vector::ZERO);
    let near = ship_at(&mut world, 2, Vector::new(0.0, 0.0, 900.0));
    let mut ui = Ui::new(Surface::new(1024, 768));
    let mut reader = IniReader::new();
    let id = create(&mut reader, &mut ui).unwrap().window().unwrap();
    // The panel found object 3 lost, but the ship has since picked another.
    ui.widget_mut::<HudTarget>(id).unwrap().pending_lost_clear = Some(3);
    target(&mut world, me, near);
    assert!(apply(&mut ui, &mut world, me).is_empty());
    assert_eq!(ship_target(&world, me), Some(near));
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().pending_lost_clear, None);
}

/// `SyncPlayerTarget`'s `CShip::VerifyTarget`: without a target the
/// sub-target is reset; with one, a sub-target whose instance is not under
/// the target's root instance (an unknown part, an object that is not
/// equipped) is reset, the root itself (1) kept while the target has an
/// instance.
#[test]
fn verify_target_resets_a_sub_target_not_on_the_target() {
    let mut world = crate::player_behavior::formation_tests::world();
    let me = ship_at(&mut world, 1, Vector::ZERO);
    let other = ship_at(&mut world, 2, Vector::new(0.0, 0.0, 500.0));
    let sub = |world: &World| world.get(me).unwrap().as_ship().unwrap().sub_target;
    let set_sub = |world: &mut World, s: u16| {
        world.get_mut(me).unwrap().as_ship_mut().unwrap().sub_target = s;
    };
    // No target.
    set_sub(&mut world, 0x40);
    world.verify_target(me);
    assert_eq!(sub(&world), SUBOBJ_ID_NONE);
    // A target and an equipment id it does not carry.
    target(&mut world, me, other);
    set_sub(&mut world, 0x40);
    world.verify_target(me);
    assert_eq!(sub(&world), SUBOBJ_ID_NONE);
    // The root: kept when the target has its instance, else reset.
    set_sub(&mut world, 1);
    world.verify_target(me);
    let rooted = world.get(other).unwrap().engine.instance.is_some();
    assert_eq!(sub(&world), if rooted { 1 } else { SUBOBJ_ID_NONE });
    assert!(!world.is_descendant(None, None));
}

/// The information window's view of a target ship (`ShowObjectInfo`'s
/// reads): visited (not a solar), its name, its attitude, its hull as a
/// truncated percentage, no shield without a shield, its group; with type
/// bits outside 0x7f0100 none of those lines.
#[test]
fn the_view_carries_what_the_information_window_shows_of_a_ship() {
    let mut world = crate::player_behavior::formation_tests::world();
    let me = ship_at(&mut world, 1, Vector::ZERO);
    let other = ship_at(&mut world, 2, Vector::new(0.0, 0.0, 500.0));
    {
        let o = world.get_mut(other).unwrap();
        o.simple.type_bits = 0x1_0000;
        o.simple.hit_pts = 199.0;
        o.simple.max_hit_pts = 300.0;
        o.as_ship_mut().unwrap().group_name_id = 0x1234;
    }
    target(&mut world, me, other);
    let info = view_of(&mut world, me).unwrap().info;
    assert_eq!(info.visit, 1);
    assert_eq!(info.type_bits, 0x1_0000);
    assert!(info.attitude.is_some());
    // 199 / 300 * 100 = 66.33: truncated.
    assert_eq!(info.hull, Some(66));
    assert_eq!(info.shield, None);
    assert_eq!(info.group, 0x1234);
    assert_eq!(info.loot_info, None);
    assert_eq!(info.waypoint, None);
    world.get_mut(other).unwrap().simple.type_bits = 0x2;
    let info = view_of(&mut world, me).unwrap().info;
    assert_eq!((info.attitude, info.hull, info.group), (None, None, 0));
}

/// PT78: the cloak and 10 km clear looks the target up among the client's
/// ships only (`ClientObjDb_FindObject(id, 1)`): a far solar stays the
/// target, a far ship does not, and a target without a client object is
/// lost.
#[test]
fn only_a_far_ship_is_cleared_not_a_far_solar() {
    use crate::objects::{ClientObject, ClientObjectKind, ClientObjects};
    let world = crate::player_behavior::formation_tests::world();
    let object = |id, kind| ClientObject {
        id,
        kind,
        archetype: 0,
        handle: None,
        remote_physics: false,
    };
    let mut objects = ClientObjects::default();
    let _ = objects.register(object(40, ClientObjectKind::Solar), &world);
    let _ = objects.register(object(11, ClientObjectKind::Ship), &world);
    let far = |id| TargetView {
        id,
        far: true,
        cloaked: true,
        ..TargetView::default()
    };
    let mut solar = far(40);
    crate::hud::sync_target_objects(&mut solar, Some(&objects));
    assert!(!solar.lost && !solar.far && !solar.cloaked);
    let mut ship = far(11);
    crate::hud::sync_target_objects(&mut ship, Some(&objects));
    assert!(!ship.lost && ship.far && ship.cloaked);
    // A mission's mark keeps a far ship, not a cloaked one.
    objects.set_watch_listed(11, 1);
    let mut marked = far(11);
    crate::hud::sync_target_objects(&mut marked, Some(&objects));
    assert!(!marked.lost && !marked.far && marked.cloaked);
    let mut gone = far(12);
    crate::hud::sync_target_objects(&mut gone, Some(&objects));
    assert!(gone.lost);
}

/// A draw host recording the immediate calls, its viewport the whole
/// screen.
struct ImmHost {
    quads: neuron_client::ui::quad_batch::QuadBatcher,
    log: neuron_client::ui::immediate::ImmediateLog,
}

impl ImmHost {
    fn new() -> Self {
        Self {
            quads: neuron_client::ui::quad_batch::QuadBatcher::default(),
            log: neuron_client::ui::immediate::ImmediateLog {
                viewport: [0, 0, 1024, 768],
                ..Default::default()
            },
        }
    }
}

impl DrawHost for ImmHost {
    fn quads(&mut self) -> &mut neuron_client::ui::quad_batch::QuadBatcher {
        &mut self.quads
    }
    fn immediate(&mut self) -> Option<&mut dyn Immediate> {
        Some(&mut self.log)
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[test]
fn the_view_s_draw_sets_the_view_camera_then_puts_the_screen_back() {
    use neuron_client::ui::immediate::Call;
    let (mut ui, id) = open_on_view();
    let mut host = ImmHost::new();
    ui.draw_all(&mut host);
    let camera = ui.widget::<HudTarget>(id).unwrap().view_camera;
    let calls = &host.log.calls;
    let at = |c: &Call| calls.iter().position(|x| x == c);
    let viewport = at(&Call::SetViewport(Some(camera.viewport))).unwrap();
    let perspective = at(&Call::SetPerspective(
        camera.fov_y_deg,
        camera.aspect,
        camera.z_near,
        camera.z_far,
    ))
    .unwrap();
    let back = at(&Call::ApplyInterfaceCamera).unwrap();
    let saved = at(&Call::SetViewportRect([0, 0, 1024, 768])).unwrap();
    assert!(viewport < perspective && perspective < back && back < saved);
    // Not a wire sphere (its part cache is not drawn), no scanner, no
    // flashing sub-target: nothing else.
    assert_eq!(saved, calls.len() - 1);
    assert!(!calls.iter().any(|c| matches!(c, Call::Begin(_))));
}

#[test]
fn a_wire_view_draws_its_sphere_and_the_flashing_sub_target_s_bracket() {
    use neuron_client::ui::immediate::Call;
    let (mut ui, id) = open_on_view();
    let mut view = ui
        .widget::<HudTarget>(id)
        .unwrap()
        .view_object()
        .cloned()
        .unwrap();
    view.caption.type_bits = 1;
    view.sub_target = 0x22;
    view.geometry.physical_radius = 4.0;
    view.geometry.sub_target_center = Some(Vector::new(0.13, 0.07, 0.0));
    set_player_target(&mut ui, id, Some(Some(view)));
    ui.update_all(FRAME);
    let mut host = ImmHost::new();
    ui.draw_all(&mut host);
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert_eq!(t.view_camera.fov_y_deg, view_camera::WIRE_FOV_Y);
    let calls = &host.log.calls;
    assert!(calls.contains(&Call::Disable(capability::DEPTH_TEST)));
    assert!(calls.contains(&Call::Color4ubv(view_draw::wire_colour(
        crate::hud::receiver::HUD_CHROME
    ))));
    let loops = calls
        .iter()
        .filter(|c| **c == Call::Begin(neuron_client::ui::immediate::primitive::LINE_LOOP))
        .count();
    assert_eq!(loops, 14);
    // After the screen is put back, the bracket in the interface camera's
    // box, ending with the camera applied again.
    let saved = calls
        .iter()
        .position(|c| *c == Call::SetViewportRect([0, 0, 1024, 768]))
        .unwrap();
    assert!(calls[saved..].contains(&Call::SetOrtho2DFor(ui.camera.viewport)));
    assert!(calls[saved..].contains(&Call::Color3ub(0xff, 0, 0)));
    assert_eq!(calls.last(), Some(&Call::ApplyInterfaceCamera));
}

#[test]
fn a_view_draws_its_part_cache_with_its_damage_colours() {
    use super::part_cache::{EquipColour, GroupColour, PartKey, SourcePart, ViewWires};
    use neuron_client::ui::immediate::Call;
    let (mut ui, id) = open_on_view();
    let mut view = ui
        .widget::<HudTarget>(id)
        .unwrap()
        .view_object()
        .cloned()
        .unwrap();
    let line = |key, parent| SourcePart {
        key,
        parent,
        vertices: vec![Vector::ZERO, Vector::new(1.0, 0.0, 0.0)],
        indices: vec![0, 1],
    };
    view.geometry.wires = Some(std::sync::Arc::new(ViewWires {
        id: 7,
        parts: vec![
            line(PartKey::Part(0), None),
            line(PartKey::Part(0xabc), Some(0)),
            line(PartKey::Equip(0x22), None),
        ],
    }));
    view.geometry.groups = vec![GroupColour {
        sub_id: 5,
        part_crc: 0xabc,
        health: 0.6,
    }];
    view.geometry.equipment = vec![EquipColour {
        sub_id: 0x22,
        health: 1.0,
        gun_active: Some(false),
    }];
    set_player_target(&mut ui, id, Some(Some(view)));
    ui.update_all(FRAME);
    let mut host = ImmHost::new();
    ui.draw_all(&mut host);
    let t = ui.widget::<HudTarget>(id).unwrap();
    let eye = t.view_camera.clone().view_transform();
    assert!(
        host.log
            .calls
            .contains(&Call::PartLines(eye, Transform::IDENTITY, 6, 6))
    );
    let (vertices, indices) = &host.log.part_lines[0];
    assert_eq!(indices, &[0, 1, 2, 3, 4, 5]);
    let chrome = crate::hud::receiver::HUD_CHROME;
    use super::part_cache::{chrome_argb, dim, pack_tag};
    // The root in the dimmed chrome, the damaged group in its band's colour
    // dimmed, the inactive gun in the chrome.
    assert_eq!(vertices[0].1, pack_tag(dim(chrome_argb(chrome))));
    assert_eq!(vertices[2].1, pack_tag(dim(0xff40_80ff)));
    assert_eq!(vertices[4].1, pack_tag(chrome_argb(chrome)));
}
