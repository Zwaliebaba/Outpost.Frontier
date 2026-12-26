use super::step::{BeamQuery, PhantomDesc};
use super::*;
use crate::physics::ivp::IvpRandom;

fn constants() -> PhySysConstants {
    PhySysConstants::default()
}

fn parms(mass: f32, name: &[u8]) -> CreateParms {
    CreateParms {
        mass,
        linear_damping: 0.0,
        angular_damping: Vector::ZERO,
        name: name.to_vec(),
        enable_collisions: true,
        inertia: None,
    }
}

fn ball(world: &mut PhysicsWorld, key: u64, radius: f32, position: Vector) -> BodyHandle {
    world.create_body(BodyDesc {
        user_key: key,
        geometry: Geometry::ball(radius),
        parms: parms(10.0, key.to_string().as_bytes()),
        position,
        orientation: Matrix::IDENTITY,
        pin_mass_center: false,
    })
}

/// A wall 4 m thick of two halves, one above the other.
fn two_piece_wall(world: &mut PhysicsWorld, key: u64) -> BodyHandle {
    let half = |y: f32| {
        crate::physics::shape::Ledge::new(
            0,
            parry3d::shape::SharedShape::convex_hull(
                &[-2.0, 2.0]
                    .into_iter()
                    .flat_map(|x| [y, y + 9.0].map(|y| (x, y)))
                    .flat_map(|(x, y)| [-9.0, 9.0].map(|z| [x, y, z].into()))
                    .collect::<Vec<_>>(),
            )
            .unwrap(),
        )
    };
    let geometry = Geometry {
        ledges: std::sync::Arc::new(vec![half(-9.0), half(0.0)]),
        ..Geometry::cuboid(Vector::new(-2.0, -9.0, -9.0), Vector::new(2.0, 9.0, 9.0))
    };
    world.create_body(BodyDesc {
        user_key: key,
        geometry,
        parms: parms(10.0, key.to_string().as_bytes()),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        pin_mass_center: false,
    })
}

fn step(world: &mut PhysicsWorld, host: &mut dyn ControllerHost, random: &mut IvpRandom, dt: f32) {
    world.clear_collisions();
    world.simulate_dtime(dt, host, random);
}

struct Thrust(Vector);

impl ControllerHost for Thrust {
    fn do_simulation_controller(&mut self, key: u64, context: &mut ControllerContext<'_>) {
        assert_eq!(key, 99);
        let dt = context.event.delta_time;
        assert!(context.core().mass > 0.0);
        context.push(self.0, dt);
        context.rotate(Vector::new(0.0, 0.0, 1.0), dt);
    }
}

/// Controllers that write down each run and push by the force the test
/// last set; those of `pause` pause the step.
struct Pausing {
    pause: &'static [u64],
    force: f32,
    ran: Vec<u64>,
}

impl ControllerHost for Pausing {
    fn do_simulation_controller(&mut self, key: u64, context: &mut ControllerContext<'_>) {
        self.ran.push(key);
        let dt = context.event.delta_time;
        context.push(Vector::new(self.force, key as f32, 0.0), dt);
        context.rotate(Vector::new(0.0, 0.0, key as f32), dt);
        if self.pause.contains(&key) {
            context.pause_step();
        }
    }
}

/// Two bodies with three and two controllers, awake after a first step.
fn pausing_world() -> (PhysicsWorld, IvpRandom, [BodyHandle; 2]) {
    let mut world = PhysicsWorld::new(1, &constants());
    let random = IvpRandom::default();
    let a = ball(&mut world, 1, 1.0, Vector::new(5.0, 0.0, 0.0));
    let b = ball(&mut world, 2, 1.0, Vector::new(-50.0, 0.0, 0.0));
    for (body, key, priority) in [(a, 11, 1), (a, 12, 2), (a, 13, 3), (b, 21, 1), (b, 22, 2)] {
        assert!(world.register_controller(body, key, priority).is_some());
    }
    for body in [a, b] {
        world.add_to_velocity(body, Vector::new(1.0, 0.0, 0.0));
    }
    (world, random, [a, b])
}

/// D731: a step a controller pauses runs every controller once, in the
/// order of the whole step, and ends in the same bits when the game does
/// nothing in the pause.
#[test]
fn a_paused_step_is_the_whole_step() {
    let run = |pause: &'static [u64]| {
        let (mut world, mut random, bodies) = pausing_world();
        let mut host = Pausing {
            pause,
            force: 3.0,
            ran: Vec::new(),
        };
        let mut pauses = Vec::new();
        for _ in 0..40 {
            world.clear_collisions();
            let mut paused = world.start_step(1.0 / 30.0, &mut host, &mut random);
            while paused {
                pauses.push(*host.ran.last().unwrap());
                paused = world.resume_step(&mut host, &mut random);
            }
        }
        let cores: Vec<String> = bodies
            .iter()
            .map(|b| format!("{:?}", world.core(*b).unwrap()))
            .collect();
        let clock = format!("{:?}", world.clock);
        (host.ran, cores, clock, random.seed, pauses)
    };
    let whole = run(&[]);
    assert_eq!(whole.0.len(), 40 * 5);
    assert!(whole.4.is_empty());
    let paused = run(&[13, 12, 21]);
    assert_eq!(paused.4.len(), 40 * 3);
    assert_eq!(paused.0, whole.0, "the controllers and their order");
    assert_eq!(paused.1, whole.1, "the cores");
    assert_eq!(paused.2, whole.2, "the clock");
    assert_eq!(paused.3, whole.3, "the random seed");

    // `simulate_dtime` passes the pauses over.
    let (mut world, mut random, bodies) = pausing_world();
    let mut host = Pausing {
        pause: &[12],
        force: 3.0,
        ran: Vec::new(),
    };
    for _ in 0..40 {
        step(&mut world, &mut host, &mut random, 1.0 / 30.0);
    }
    assert_eq!(host.ran, whole.0);
    assert_eq!(format!("{:?}", world.core(bodies[0]).unwrap()), whole.1[0]);
}

/// D731: what the game changes in the pause holds for the controllers
/// that follow in the same PSI, not for those that ran.
#[test]
fn the_controllers_after_a_pause_see_what_the_game_did_in_it() {
    let (mut world, mut random, [a, _]) = pausing_world();
    let mut host = Pausing {
        pause: &[12],
        force: 3.0,
        ran: Vec::new(),
    };
    assert!(world.start_step(1.0 / 30.0, &mut host, &mut random));
    let at_pause = host.ran.clone();
    assert_eq!(at_pause.last(), Some(&12));
    assert!(!at_pause.contains(&11));
    host.force = 0.0;
    assert!(!world.resume_step(&mut host, &mut random));
    assert_eq!(host.ran[at_pause.len()..].first(), Some(&11));
    // Keys 13 and 12 pushed along x, 11 no more. The push is in the
    // velocity change the next step commits.
    step(&mut world, &mut NoControllers, &mut random, 1.0 / 30.0);
    // It began at 1 m/s.
    let gained = world.velocity(a, true).x - 1.0;
    let one = 3.0 / 30.0 / 10.0;
    assert!((gained - 2.0 * one).abs() < 1e-3, "gained {gained}");
}

#[test]
fn bodies_start_frozen_and_wake_on_push() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let h = ball(&mut world, 1, 1.0, Vector::new(5.0, 0.0, 0.0));
    assert!(world.core(h).unwrap().is_frozen());
    assert_eq!(world.moving_object_count(), 0);
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    assert_eq!(world.transform(h).unwrap().0, Vector::new(5.0, 0.0, 0.0));
    world.add_to_velocity(h, Vector::new(10.0, 0.0, 0.0));
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    assert_eq!(world.moving_objects(), &[h]);
    assert_eq!(world.velocity(h, true), Vector::new(10.0, 0.0, 0.0));
    // The body sits at the PSI start; by the next PSI it is 0.5 m on.
    let (p, _) = world.transform(h).unwrap();
    assert!((p.x - 5.5).abs() < 1e-5, "{p:?}");
    assert_eq!(world.user_key(h), Some(1));
    assert!(world.contains(h));
    assert_eq!(world.mass(h), Some(10.0));
    assert_eq!(world.moment_of_inertia(h), Some(Vector::new(4.0, 4.0, 4.0)));
}

#[test]
fn controllers_push_through_the_hook() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let h = ball(&mut world, 1, 1.0, Vector::ZERO);
    let c = world
        .register_controller(h, 99, CONTROLLER_PRIORITY)
        .unwrap();
    let mut host = Thrust(Vector::new(100.0, 0.0, 0.0));
    for _ in 0..10 {
        step(&mut world, &mut host, &mut random, 0.1);
    }
    // 100 N on 10 kg for 1 s.
    let v = world.velocity(h, true);
    assert!((v.x - 10.0).abs() < 1e-4, "{v:?}");
    assert!(world.angular_velocity_os(h).z > 0.0);
    world.unregister_controller(c);
    let before = world.velocity(h, true);
    step(&mut world, &mut host, &mut random, 0.1);
    assert_eq!(world.velocity(h, true), before);
}

#[test]
fn controller_buckets_follow_registration_and_rebuilds() {
    let mut world = PhysicsWorld::new(1, &constants());
    let h = ball(&mut world, 1, 1.0, Vector::ZERO);
    let a = world
        .register_controller(h, 1, CONTROLLER_PRIORITY)
        .unwrap();
    world
        .register_controller(h, 2, CONTROLLER_PRIORITY)
        .unwrap();
    world
        .register_controller(h, 3, CONTROLLER_PRIORITY)
        .unwrap();
    // The last registered runs first.
    assert_eq!(world.controller_run_order(h), vec![3, 2, 1]);
    // A rebuilt unit runs them in registration order.
    world.rebuild_controller_buckets(h);
    assert_eq!(world.controller_run_order(h), vec![1, 2, 3]);
    // A controller registered again joins the buckets at the end.
    world.unregister_controller(a);
    world
        .register_controller(h, 4, CONTROLLER_PRIORITY)
        .unwrap();
    assert_eq!(world.controller_run_order(h), vec![4, 2, 3]);
    world.rebuild_controller_buckets(h);
    assert_eq!(world.controller_run_order(h), vec![2, 3, 4]);
}

#[test]
fn damping_and_sleep() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let h = ball(&mut world, 1, 1.0, Vector::ZERO);
    world.set_damping(h, 1.0, Vector::new(1.0, 1.0, 1.0));
    assert_eq!(world.damping(h), Some((1.0, Vector::new(1.0, 1.0, 1.0))));
    world.add_to_velocity(h, Vector::new(1.0, 0.0, 0.0));
    for _ in 0..200 {
        step(&mut world, &mut NoControllers, &mut random, 0.1);
    }
    assert!(
        world.core(h).unwrap().is_frozen(),
        "an idle body goes to sleep"
    );
    assert_eq!(world.moving_object_count(), 0);
    assert_eq!(world.velocity(h, true), Vector::ZERO);
}

#[test]
fn head_on_balls_bounce_with_the_contact_elasticity() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let a = ball(&mut world, 1, 1.0, Vector::new(-3.0, 0.0, 0.0));
    let b = ball(&mut world, 2, 1.0, Vector::new(3.0, 0.0, 0.0));
    world.add_to_velocity(a, Vector::new(20.0, 0.0, 0.0));
    world.add_to_velocity(b, Vector::new(-20.0, 0.0, 0.0));
    let mut events = Vec::new();
    for _ in 0..10 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
        events.extend_from_slice(world.collisions());
    }
    assert_eq!(events.len(), 1, "{events:?}");
    let event = events[0];
    assert_eq!((event.object_a, event.object_b), (1, 2));
    assert!(event.surface_normal.x > 0.99, "the normal points to B");
    // B's velocity minus A's (D89).
    assert!((event.relative_velocity.x + 40.0).abs() < 1e-3);
    let (va, vb) = (world.velocity(a, true), world.velocity(b, true));
    // The root of 0.9 × 0.9 (`IVP_Material_Manager::get_elasticity`,
    // `IVP_Impact_Solver::DoImpactSystem`; PT341).
    assert!(
        (va.x + 18.0).abs() < 1e-3 && (vb.x - 18.0).abs() < 1e-3,
        "{va:?} {vb:?}"
    );
    let damage = crate::physics::CollisionDamage::default();
    assert_eq!(
        damage.calc_collision_damage(1, event.relative_velocity, event.surface_normal),
        0.0
    );
}

#[test]
fn same_group_passes_through_and_filters_apply() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let a = ball(&mut world, 1, 1.0, Vector::new(-3.0, 0.0, 0.0));
    let b = ball(&mut world, 2, 1.0, Vector::new(3.0, 0.0, 0.0));
    world.set_collision_group(a, b"fleet_long_name");
    world.set_collision_group(b, b"fleet_long_other");
    assert_eq!(world.collision_group(a), b"fleet_l".to_vec());
    world.add_to_velocity(a, Vector::new(40.0, 0.0, 0.0));
    for _ in 0..5 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
        assert!(world.collisions().is_empty());
    }
    assert!(world.velocity(a, true).x > 39.0);
    world.set_collision_group(b, b"");
    world.set_collision_filter(Some(|_, _| false));
    world.set_collision_state(a, false);
    assert!(!world.collision_state(a));
}

#[test]
fn fast_small_bodies_do_not_tunnel() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let wall = world.create_body(BodyDesc {
        user_key: 1,
        geometry: Geometry::cuboid(
            Vector::new(-0.05, -10.0, -10.0),
            Vector::new(0.05, 10.0, 10.0),
        ),
        parms: parms(1.0e6, b"1"),
        position: Vector::new(10.0, 0.0, 0.0),
        orientation: Matrix::IDENTITY,
        pin_mass_center: true,
    });
    let bullet = ball(&mut world, 2, 0.05, Vector::ZERO);
    world.set_single_contact(bullet, true);
    world.add_to_velocity(bullet, Vector::new(900.0, 0.0, 0.0));
    let mut hit = false;
    for _ in 0..3 {
        step(&mut world, &mut NoControllers, &mut random, 0.0999);
        hit |= !world.collisions().is_empty();
    }
    assert!(hit);
    assert!(
        !world.collision_state(bullet),
        "a projectile leaves after its first contact"
    );
    assert!(world.transform(bullet).unwrap().0.x < 10.0);
    assert!(world.contains(wall));
}

/// Two boxes that meet face against face, the one 1 m higher: IVP's impact
/// is at a corner, not in the middle of the shared face, so both turn
/// (PT341, `ram_ship`). Where two edges cross, the impact is where they do.
#[test]
fn faces_and_edges_that_lie_together_meet_at_a_corner() {
    let boxed = |world: &mut PhysicsWorld, key: u64, [x, y, z]: [f32; 3], position, orientation| {
        let corners: Vec<_> = [-x, x]
            .into_iter()
            .flat_map(|x| [-y, y].map(|y| (x, y)))
            .flat_map(|(x, y)| [-z, z].map(|z| [x, y, z].into()))
            .collect();
        let hull = parry3d::shape::SharedShape::convex_hull(&corners).unwrap();
        let geometry = Geometry {
            ledges: std::sync::Arc::new(vec![crate::physics::shape::Ledge::new(0, hull)]),
            ..Geometry::cuboid(Vector::new(-x, -y, -z), Vector::new(x, y, z))
        };
        world.create_body(BodyDesc {
            user_key: key,
            geometry,
            parms: parms(10.0, key.to_string().as_bytes()),
            position,
            orientation,
            pin_mass_center: false,
        })
    };
    let meet = |half: [f32; 3], position, turned: [Matrix; 2]| {
        let mut world = PhysicsWorld::new(1, &constants());
        let mut random = IvpRandom::default();
        let a = boxed(&mut world, 1, half, Vector::ZERO, turned[0]);
        let b = boxed(&mut world, 2, half, position, turned[1]);
        world.add_to_velocity(a, Vector::new(20.0, 0.0, 0.0));
        for _ in 0..10 {
            step(&mut world, &mut NoControllers, &mut random, 0.05);
            if !world.collisions().is_empty() {
                break;
            }
        }
        assert_eq!(world.collisions().len(), 1);
        let point = world.collisions()[0].point;
        // B sleeps, and takes its turn when it wakes in the next step.
        step(&mut world, &mut NoControllers, &mut random, 0.05);
        (
            point,
            world.angular_velocity_os(a),
            world.angular_velocity_os(b),
        )
    };
    let (point, wa, wb) = meet(
        [1.0, 2.0, 3.0],
        Vector::new(6.0, 1.0, 0.0),
        [Matrix::IDENTITY, Matrix::IDENTITY],
    );
    // The shared face is y -1 to 2, z -3 to 3; its corners farthest from A.
    assert!((point.y - 2.0).abs() < 1e-3, "{point:?}");
    assert!((point.z.abs() - 3.0).abs() < 1e-3, "{point:?}");
    assert!(wa != Vector::ZERO && wb != Vector::ZERO, "{wa:?} {wb:?}");

    // A's edge along z against B's edge along y: they cross on the axis.
    let c = std::f32::consts::FRAC_1_SQRT_2;
    let about_z = Matrix::from_rows([[c, -c, 0.0], [c, c, 0.0], [0.0, 0.0, 1.0]]);
    let about_y = Matrix::from_rows([[c, 0.0, c], [0.0, 1.0, 0.0], [-c, 0.0, c]]);
    let (point, ..) = meet([2.0; 3], Vector::new(8.0, 0.0, 0.0), [about_z, about_y]);
    assert!(point.y.abs() < 1e-3 && point.z.abs() < 1e-3, "{point:?}");
}

/// `PhyCollisionStateManager`: a body whose collisions are switched on, or
/// that is made, inside another one is not pushed until it has been free of
/// it; then it collides with it as with any other.
#[test]
fn a_body_is_solid_once_it_is_free() {
    for made_off in [false, true] {
        let mut world = PhysicsWorld::new(1, &constants());
        let mut random = IvpRandom::default();
        let big = ball(&mut world, 1, 10.0, Vector::ZERO);
        let small = ball(&mut world, 2, 1.0, Vector::new(5.0, 0.0, 0.0));
        if made_off {
            world.set_collision_state(small, false);
            world.set_collision_state(small, true);
        }
        assert!(world.collision_state(small));
        world.set_body_notes(true);
        world.add_to_velocity(small, Vector::new(20.0, 0.0, 0.0));
        for _ in 0..20 {
            step(&mut world, &mut NoControllers, &mut random, 0.05);
            assert!(world.collisions().is_empty(), "off {made_off}");
        }
        assert!(world.transform(small).unwrap().0.x > 12.0, "outside");
        let notes: Vec<_> = world
            .take_body_notes()
            .into_iter()
            .filter_map(|n| match n {
                BodyNote::Collisions { key: 2, what, .. } => Some(what),
                _ => None,
            })
            .collect();
        assert_eq!(notes, [CollisionChange::Waits, CollisionChange::Solid]);
        // Back again: now it is solid.
        world.add_to_velocity(small, Vector::new(-60.0, 0.0, 0.0));
        let mut hits = 0;
        for _ in 0..20 {
            step(&mut world, &mut NoControllers, &mut random, 0.05);
            hits += world.collisions().len();
        }
        assert!(hits > 0 && world.contains(big), "off {made_off}");
    }
}

/// PT333: a long body that spins beside a ball, whose centre stays, sweeps
/// its end into the ball: the contact comes in the step whose turn brings
/// them together, at the ball's side. (The cast alone, which holds the
/// rotations, never saw the two meet.)
#[test]
fn a_turning_body_meets_in_the_step_of_its_turn() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let rod = world.create_body(BodyDesc {
        user_key: 1,
        geometry: Geometry::cuboid(Vector::new(-10.0, -0.5, -0.5), Vector::new(10.0, 0.5, 0.5)),
        parms: parms(10.0, b"rod"),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        pin_mass_center: false,
    });
    let rock = ball(&mut world, 2, 1.0, Vector::new(0.0, 0.0, 8.0));
    world.deactivate(rock);
    world.add_to_angular_velocity_os(rod, Vector::new(0.0, 1.5, 0.0));
    // Where the rod points before each step, the ball at 90 degrees.
    let mut turned = 0.0_f32;
    let contact = (0..60).find_map(|_| {
        let before = turned;
        step(&mut world, &mut NoControllers, &mut random, 0.05);
        let m = world.transform(rod).unwrap().1.m;
        turned = m[2][0].abs().atan2(m[0][0].abs()).to_degrees();
        world.collisions().first().map(|c| (before, turned, *c))
    });
    let (before, after, contact) = contact.expect("the rod reaches the ball");
    // The rod's side, half a metre off its axis, touches a ball of 1 m at
    // 8 m when the axis is asin(1.5 / 8) short of it.
    let touch = 90.0 - (1.5_f32 / 8.0).asin().to_degrees();
    assert!(before < touch, "{before} {touch} {after}");
    assert!(
        touch < before + 1.5 * 0.05_f32.to_degrees() + 0.1,
        "{before} {touch}"
    );
    let p = contact.point;
    let to_ball = Vector::new(p.x, p.y, p.z - 8.0);
    let off = (to_ball.x * to_ball.x + to_ball.y * to_ball.y + to_ball.z * to_ball.z).sqrt();
    assert!((off - 1.0).abs() < 0.05, "{off} from the ball's centre");
}

/// PT333: a piece 50 m off the axis of a fast turn, 7.5 m further on its
/// arc with every step, meets a ball that stands where a step leaves it. The
/// cast sees nothing and the piece's bounds are apart at the step's start;
/// those of its end find the ball. Both with a second piece at the axis and
/// alone, when the body's own bounds have to follow the arc too.
#[test]
fn a_piece_far_off_the_axis_meets_where_its_arc_ends() {
    let piece = |x: f32| {
        let corners: Vec<_> = (0..8)
            .map(|i| [1, 2, 4].map(|bit| if i & bit != 0 { 0.5_f32 } else { -0.5 }))
            .map(|c| [x + c[0], c[1], c[2]].into())
            .collect();
        crate::physics::shape::Ledge::new(
            0,
            parry3d::shape::SharedShape::convex_hull(&corners).unwrap(),
        )
    };
    for pieces in [vec![piece(0.0)], vec![piece(0.0), piece(-50.0)]] {
        let count = pieces.len();
        let geometry = Geometry {
            ledges: std::sync::Arc::new(pieces),
            mass_center: [-50.0, 0.0, 0.0],
            ..Geometry::ball(0.5)
        };
        let spin = |at: Option<Vector>| {
            let mut world = PhysicsWorld::new(1, &constants());
            let mut random = IvpRandom::default();
            let arm = world.create_body(BodyDesc {
                user_key: 1,
                geometry: Geometry {
                    kind: crate::physics::shape::GeometryKind::Polygon,
                    ..geometry.clone()
                },
                parms: parms(10.0, b"arm"),
                position: Vector::ZERO,
                orientation: Matrix::IDENTITY,
                pin_mass_center: false,
            });
            if let Some(at) = at {
                let rock = ball(&mut world, 2, 1.0, at);
                world.deactivate(rock);
            }
            world.add_to_angular_velocity_os(arm, Vector::new(0.0, 3.0, 0.0));
            (1..=6)
                .map(|_| {
                    world.clear_collisions();
                    step(&mut world, &mut NoControllers, &mut random, 0.05);
                    let hit = !world.collisions().is_empty();
                    (world.transform(arm).unwrap().0, hit)
                })
                .collect::<Vec<_>>()
        };
        let free = spin(None);
        let gone = |a: Vector, b: Vector| (a.x - b.x).hypot(a.z - b.z);
        assert!(gone(free[3].0, free[4].0) > 5.0, "{free:?}");
        let hits: Vec<bool> = spin(Some(free[4].0)).iter().map(|s| s.1).collect();
        assert_eq!(
            hits.iter().position(|h| *h),
            Some(4),
            "{count} pieces: {hits:?}"
        );
    }
}

/// A piece of debris in a station's arm (bp1 f1452): a body of several
/// shapes does not count as one that is in the way.
#[test]
fn a_body_in_a_compound_is_solid_at_once() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let wall = two_piece_wall(&mut world, 1);
    world.deactivate(wall);
    let small = ball(&mut world, 2, 4.0, Vector::new(5.0, 0.7, -0.4));
    world.add_to_velocity(small, Vector::new(-20.0, 0.0, 0.0));
    step(&mut world, &mut NoControllers, &mut random, 0.1);
    assert_eq!(world.collisions().len(), 1);
}

/// A drifting rock that is placed in another one (neb1 f295) stays a
/// phantom, out of it too, until it is placed anew.
#[test]
fn a_body_without_updates_is_solid_only_when_switched_on_free() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let _big = ball(&mut world, 1, 10.0, Vector::ZERO);
    let rock = ball(&mut world, 2, 1.0, Vector::new(5.0, 0.0, 0.0));
    world.never_updated(rock);
    world.add_to_velocity(rock, Vector::new(20.0, 0.0, 0.0));
    let mut fly = |world: &mut PhysicsWorld, steps: u32| {
        let mut hits = 0;
        for _ in 0..steps {
            step(world, &mut NoControllers, &mut random, 0.05);
            hits += world.collisions().len();
        }
        hits
    };
    assert_eq!(fly(&mut world, 20), 0);
    assert!(world.transform(rock).unwrap().0.x > 12.0, "outside");
    world.add_to_velocity(rock, Vector::new(-60.0, 0.0, 0.0));
    assert_eq!(fly(&mut world, 30), 0, "through the other one");
    assert!(world.transform(rock).unwrap().0.x < -12.0, "and out");
    world.set_collision_state(rock, false);
    world.set_collision_state(rock, true);
    fly(&mut world, 1);
    world.add_to_velocity(rock, Vector::new(80.0, 0.0, 0.0));
    assert!(fly(&mut world, 30) > 0, "placed anew");
}

/// The impacts of one PSI come in the order of their times, as IVP's events
/// do; those of one moment in the order the bodies were made, not in that of
/// their slots, which are used again.
#[test]
fn the_impacts_of_a_psi_come_in_time_order() {
    // Two shots at one target: `near` and `far` are their distances, and
    // `reused` makes them in two freed slots, which come back in reverse.
    let hits = |near: f32, far: f32, reused: bool| {
        let mut world = PhysicsWorld::new(1, &constants());
        let mut random = IvpRandom::default();
        let old = [
            ball(&mut world, 8, 1.0, Vector::new(0.0, 500.0, 0.0)),
            ball(&mut world, 9, 1.0, Vector::new(0.0, 600.0, 0.0)),
        ];
        ball(&mut world, 1, 5.0, Vector::ZERO);
        if reused {
            for body in old {
                world.destroy_body(body);
            }
        }
        for (key, x) in [(2, -near), (3, far)] {
            let shot = ball(&mut world, key, 0.1, Vector::new(x, 0.0, 0.0));
            world.set_single_contact(shot, true);
            world.add_to_velocity(shot, Vector::new(-x.signum() * 400.0, 0.0, 0.0));
        }
        let mut order = Vec::new();
        for _ in 0..3 {
            step(&mut world, &mut NoControllers, &mut random, 0.0999);
            let events = world.collisions();
            order.extend(events.iter().map(|e| e.object_a.max(e.object_b)));
        }
        order
    };
    for reused in [false, true] {
        assert_eq!(hits(12.0, 20.0, reused), [2, 3], "reused {reused}");
        assert_eq!(hits(20.0, 12.0, reused), [3, 2], "reused {reused}");
        assert_eq!(hits(15.0, 15.0, reused), [2, 3], "reused {reused}");
    }
}

/// A projectile that meets two bodies in one PSI hits the first alone: it
/// leaves the simulation in that contact.
#[test]
fn a_projectile_hits_one_body_in_a_psi() {
    for (first, second) in [(10.0, 15.0), (15.0, 10.0)] {
        let mut world = PhysicsWorld::new(1, &constants());
        let mut random = IvpRandom::default();
        for (key, x) in [(1, first), (2, second)] {
            let body = ball(&mut world, key, 1.0, Vector::new(x, 0.0, 0.0));
            // Towards the shot, so that they still meet once it has stopped.
            world.add_to_velocity(body, Vector::new(-20.0, 0.0, 0.0));
        }
        let shot = ball(&mut world, 3, 0.1, Vector::ZERO);
        world.set_single_contact(shot, true);
        world.add_to_velocity(shot, Vector::new(900.0, 0.0, 0.0));
        let mut hits = Vec::new();
        for _ in 0..3 {
            step(&mut world, &mut NoControllers, &mut random, 0.0999);
            // The first body, pushed, can bump into the second.
            let events = world.collisions().iter().map(|e| (e.object_a, e.object_b));
            hits.extend(
                events
                    .filter(|e| e.0 == 3 || e.1 == 3)
                    .map(|e| e.0.min(e.1)),
            );
        }
        assert_eq!(hits, [if first < second { 1 } else { 2 }]);
    }
}

#[test]
fn rays_spheres_and_detached_parts() {
    let mut world = PhysicsWorld::new(1, &constants());
    let near = ball(&mut world, 1, 1.0, Vector::new(10.0, 0.0, 0.0));
    let far = ball(&mut world, 2, 1.0, Vector::new(20.0, 0.0, 0.0));
    let hits = world.find_ray_collisions(Vector::ZERO, Vector::new(100.0, 0.0, 0.0), 8);
    assert_eq!(
        hits.iter().map(|h| h.user_key).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!((hits[0].point.x - 9.0).abs() < 1e-4);
    assert!(hits[0].normal.x < -0.99);
    assert_eq!(
        world
            .find_ray_collisions(Vector::ZERO, Vector::new(100.0, 0.0, 0.0), 1)
            .len(),
        1
    );
    let only = world.find_ray_intersect(far, Vector::ZERO, Vector::new(100.0, 0.0, 0.0), 4);
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].body, far);
    world.set_part_attached(near, 0, false);
    assert_eq!(
        world.find_ray_collisions(Vector::ZERO, Vector::new(100.0, 0.0, 0.0), 8)[0].user_key,
        2
    );
    world.set_part_attached(near, 0, true);
    assert_eq!(
        world.find_sphere_collisions(Vector::new(11.5, 0.0, 0.0), 1.0, 8),
        vec![1]
    );
    assert_eq!(
        world.find_sphere_collisions(Vector::new(15.0, 0.0, 0.0), 5.5, 1),
        vec![1]
    );
    assert!(
        world
            .find_sphere_collisions(Vector::new(15.0, 0.0, 0.0), 1.0, 8)
            .is_empty()
    );
}

/// The queries over all bodies walk IVP's OV tree, which a body leaves with
/// its collisions (`enable_collision_detection(false)`), so they do not
/// find it; `FindRayIntersect` tests its one body whatever its state. A
/// body whose contacts the port stopped is still found.
#[test]
fn the_queries_skip_a_body_without_collisions() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let near = ball(&mut world, 1, 1.0, Vector::new(10.0, 0.0, 0.0));
    let far = ball(&mut world, 2, 1.0, Vector::new(20.0, 0.0, 0.0));
    let to = Vector::new(100.0, 0.0, 0.0);
    let found = |world: &mut PhysicsWorld| {
        let rays: Vec<u64> = world
            .find_ray_collisions(Vector::ZERO, to, 8)
            .iter()
            .map(|h| h.user_key)
            .collect();
        let sphere = world.find_sphere_collisions(Vector::new(15.0, 0.0, 0.0), 6.0, 8);
        let beam = world
            .generate_beam_collision(&BeamQuery {
                user_key: 9,
                collision_group: Vec::new(),
                start: Vector::ZERO,
                direction: Vector::new(1.0, 0.0, 0.0),
                length: 100.0,
                velocity: Vector::ZERO,
            })
            .map(|e| {
                if e.object_a == 9 {
                    e.object_b
                } else {
                    e.object_a
                }
            });
        (rays, sphere, beam)
    };
    assert_eq!(found(&mut world), (vec![1, 2], vec![1, 2], Some(1)));
    world.set_collision_state(near, false);
    assert!(!world.in_queries(near));
    assert_eq!(found(&mut world), (vec![2], vec![2], Some(2)));
    assert_eq!(world.find_ray_intersect(near, Vector::ZERO, to, 4).len(), 1);
    world.set_collision_state(near, true);
    assert_eq!(found(&mut world), (vec![1, 2], vec![1, 2], Some(1)));

    // Stopped contacts: no contact, but found.
    world.stop_contacts(near);
    assert!(!world.collision_state(near) && world.in_queries(near));
    assert_eq!(found(&mut world), (vec![1, 2], vec![1, 2], Some(1)));
    world.copy_collision_state(near, far);
    assert!(!world.collision_state(far) && world.in_queries(far));
    world.set_collision_state(far, true);
    assert!(world.collision_state(far));
    let shot = ball(&mut world, 3, 1.0, Vector::ZERO);
    world.set_single_contact(shot, true);
    world.add_to_velocity(shot, Vector::new(90.0, 0.0, 0.0));
    let mut hits = Vec::new();
    for _ in 0..6 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
        hits.extend(world.collisions().iter().map(|e| (e.object_a, e.object_b)));
    }
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0] == (2, 3) || hits[0] == (3, 2), "{hits:?}");
    // The projectile leaves the queries with its first contact.
    assert!(!world.in_queries(shot));
}

#[test]
fn phantoms_report_enter_and_leave() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let ship = ball(&mut world, 1, 1.0, Vector::new(-10.0, 0.0, 0.0));
    let p = world.create_phantom(PhantomDesc {
        geometry: Geometry::ball(3.0),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        name: Vec::new(),
        listener: true,
    });
    assert!(world.phantom_collision_state(p));
    world.add_to_velocity(ship, Vector::new(50.0, 0.0, 0.0));
    let mut events = Vec::new();
    for _ in 0..8 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
        events.extend(world.take_phantom_events());
    }
    let entered: Vec<bool> = events.iter().map(|e| e.entered).collect();
    assert_eq!(entered, vec![true, false], "{events:?}");
    assert_eq!(events[0].user_key, 1);
    assert!(world.phantom_intruders(p).is_empty());
    // A phantom attached to the ship travels with it.
    let at = world.transform(ship).unwrap().0;
    let carried = world.create_phantom(PhantomDesc {
        geometry: Geometry::cuboid(Vector::new(-1.0, -1.0, -1.0), Vector::new(1.0, 1.0, 1.0)),
        position: Vector::new(at.x, at.y + 5.0, at.z),
        orientation: Matrix::IDENTITY,
        name: Vec::new(),
        listener: false,
    });
    assert!(world.attach_phantom(carried, ship, at));
    // The ship's core takes the phantom's reach: 5 m off plus its own
    // radius.
    let radius = world.core(ship).unwrap().upper_limit_radius;
    assert!((radius - (5.0 + 3.0f32.sqrt())).abs() < 1e-4, "{radius}");
    let other = ball(&mut world, 3, 0.5, Vector::ZERO);
    let ship_x = world.transform(ship).unwrap().0.x;
    world.beam(
        other,
        Vector::new(ship_x, 5.0, 0.0),
        &Matrix::IDENTITY,
        false,
    );
    // A body made since the phantoms last looked is tested at the next
    // step's start, at the pose it has then: an intruder of that step.
    step(&mut world, &mut NoControllers, &mut random, 0.01);
    assert_eq!(world.phantom_intruders(carried), vec![3]);
    step(&mut world, &mut NoControllers, &mut random, 0.01);
    assert_eq!(world.phantom_intruders(carried), vec![3]);
    let closest = world.closest_phantom_intruder(carried, |_| true).unwrap();
    assert_eq!(closest.0, 3);
    assert!(world.take_phantom_events().is_empty(), "no listener");
    world.set_phantom_collision_state(carried, false);
    step(&mut world, &mut NoControllers, &mut random, 0.01);
    assert!(world.phantom_intruders(carried).is_empty());
    assert!(world.detach_phantom(carried));
    world.destroy_phantom(carried);
    assert!(!world.phantom_collision_state(carried));
}

#[test]
fn a_phantom_or_body_made_overlapping_enters_in_the_first_step() {
    // IVP makes the mindists of a new phantom or object when it enters the
    // OV tree and evaluates them in the next PSI, at the pose before it:
    // an overlap at creation is an intruder of the next step, as the
    // oracle's dock hails show (a ship that starts inside a station's hail
    // phantom enters it at tick 1, P3.11d).
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let ship = ball(&mut world, 1, 1.0, Vector::new(1.0, 0.0, 0.0));
    let _ = ship;
    let p = world.create_phantom(PhantomDesc {
        geometry: Geometry::ball(3.0),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        name: Vec::new(),
        listener: true,
    });
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    let events: Vec<(u64, bool)> = world
        .take_phantom_events()
        .iter()
        .map(|e| (e.user_key, e.entered))
        .collect();
    assert_eq!(events, vec![(1, true)]);
    assert_eq!(world.phantom_intruders(p), vec![1]);
    // A body made inside the phantom later enters in the step after.
    let _ = ball(&mut world, 2, 0.5, Vector::new(0.0, 1.0, 0.0));
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    let events: Vec<(u64, bool)> = world
        .take_phantom_events()
        .iter()
        .map(|e| (e.user_key, e.entered))
        .collect();
    assert_eq!(events, vec![(2, true)]);
    assert_eq!(world.phantom_intruders(p), vec![1, 2]);
    // Nothing new: nothing more.
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    assert!(world.take_phantom_events().is_empty());
}

/// PT283: a body that is a phantom for good (`phantom_physics`) gives no
/// contact, but another phantom, a missile's fuse, reports it.
#[test]
fn a_phantom_body_has_no_contact_and_is_an_intruder() {
    for solid in [true, false] {
        let mut world = PhysicsWorld::new(1, &constants());
        let mut random = IvpRandom::default();
        let hole = ball(&mut world, 1, 2.0, Vector::new(10.0, 0.0, 0.0));
        if !solid {
            world.make_body_phantom(hole);
        }
        let fuse = world.create_phantom(PhantomDesc {
            geometry: Geometry::ball(3.0),
            position: Vector::new(10.0, 4.0, 0.0),
            orientation: Matrix::IDENTITY,
            name: Vec::new(),
            listener: true,
        });
        let ship = ball(&mut world, 2, 1.0, Vector::ZERO);
        world.add_to_velocity(ship, Vector::new(40.0, 0.0, 0.0));
        let mut contacts = 0;
        for tick in 0..20 {
            step(&mut world, &mut NoControllers, &mut random, 0.05);
            contacts += world.collisions().len();
            if tick == 0 {
                assert_eq!(world.phantom_intruders(fuse), [1], "solid {solid}");
            }
        }
        assert_eq!(contacts > 0, solid);
        assert!(world.collision_state(hole));
    }
}

#[test]
fn phantoms_report_the_overlap_of_the_step_before() {
    // IVP evaluates a phantom's mindists in the PSI after the pose: a body
    // the phantom overlaps at the end of one step only (a fast one passing
    // a thin part) enters in the next step, where it no longer overlaps,
    // and leaves in the one after (the strafe missile's fuse, D177).
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let ship = ball(&mut world, 1, 1.0, Vector::new(-12.0, 0.0, 0.0));
    let p = world.create_phantom(PhantomDesc {
        geometry: Geometry::ball(3.0),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        name: Vec::new(),
        listener: true,
    });
    world.add_to_velocity(ship, Vector::new(140.0, 0.0, 0.0));
    let mut seen = Vec::new();
    for _ in 0..4 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
        let x = world.transform(ship).unwrap().0.x;
        let events: Vec<bool> = world
            .take_phantom_events()
            .iter()
            .map(|e| e.entered)
            .collect();
        seen.push((x.round(), events, world.phantom_intruders(p)));
    }
    assert_eq!(
        seen,
        vec![
            (-5.0, vec![], vec![]),
            (2.0, vec![], vec![]),
            (9.0, vec![true], vec![1]),
            (16.0, vec![false], vec![]),
        ]
    );
}

/// A ball made deep inside a body is hit where its own surface is, not
/// where the other's is (the reference's record of bp1 f1452).
#[test]
fn a_ball_inside_a_body_is_hit_on_its_own_surface() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let wall = two_piece_wall(&mut world, 1);
    world.deactivate(wall);
    // Off the box's axis, where `parry3d`'s cast finds nothing.
    let small = ball(&mut world, 2, 4.0, Vector::new(5.0, 0.7, -0.4));
    world.add_to_velocity(small, Vector::new(-20.0, 0.0, 0.0));
    // It wakes in the first step and moves in the second, 1 m of the way.
    let mut events = Vec::new();
    for _ in 0..2 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
        events.extend_from_slice(world.collisions());
    }
    assert_eq!(events.len(), 1, "{events:?}");
    let event = events[0];
    assert_eq!((event.object_a, event.object_b), (2, 1));
    let (p, n) = (event.point, event.surface_normal);
    let length = n.x.hypot(n.y).hypot(n.z);
    assert!(n.x < -0.9 && (length - 1.0).abs() < 1e-3, "{event:?}");
    for (at, center, along) in [(p.x, 5.0, n.x), (p.y, 0.7, n.y), (p.z, -0.4, n.z)] {
        assert!((at - (center + along * 4.0)).abs() < 1e-3, "{event:?}");
    }
}

/// D89: every contact in the reference's records has B's velocity minus
/// A's, the normal from A to B and a fixed body second, whichever was made
/// first.
#[test]
fn a_fixed_body_is_the_second_of_a_contact() {
    for fixed_first in [false, true] {
        let mut world = PhysicsWorld::new(1, &constants());
        let mut random = IvpRandom::default();
        let mut make = |fixed: bool| {
            if fixed {
                let h = ball(&mut world, 2, 1.0, Vector::new(3.0, 0.0, 0.0));
                world.deactivate(h);
            } else {
                let h = ball(&mut world, 1, 1.0, Vector::new(-3.0, 0.0, 0.0));
                world.add_to_velocity(h, Vector::new(20.0, 0.0, 0.0));
            }
        };
        make(fixed_first);
        make(!fixed_first);
        let mut events = Vec::new();
        for _ in 0..10 {
            step(&mut world, &mut NoControllers, &mut random, 0.05);
            events.extend_from_slice(world.collisions());
        }
        assert_eq!(events.len(), 1, "{events:?}");
        let event = events[0];
        assert_eq!((event.object_a, event.object_b), (1, 2));
        assert!((event.relative_velocity.x + 20.0).abs() < 1e-3, "{event:?}");
        assert!(event.surface_normal.x > 0.99, "{event:?}");
    }
}

#[test]
fn beams_hit_the_nearest_body_outside_their_group() {
    let mut world = PhysicsWorld::new(1, &constants());
    let own = ball(&mut world, 1, 1.0, Vector::new(5.0, 0.0, 0.0));
    world.set_collision_group(own, b"team");
    let _target = ball(&mut world, 2, 1.0, Vector::new(10.0, 0.0, 0.0));
    let event = world
        .generate_beam_collision(&BeamQuery {
            user_key: 7,
            start: Vector::ZERO,
            direction: Vector::new(1.0, 0.0, 0.0),
            length: 50.0,
            collision_group: b"team".to_vec(),
            velocity: Vector::new(600.0, 0.0, 0.0),
        })
        .unwrap();
    assert_eq!((event.object_a, event.object_b), (2, 7));
    assert!((event.point.x - 9.0).abs() < 1e-4);
    assert_eq!(event.relative_velocity, Vector::new(600.0, 0.0, 0.0));
    assert_eq!(world.collisions().len(), 1);
}

/// Against every object, IVP's ray solver first tests the OV element's
/// sphere at the core's position at the start of its PSI (`MWorldFCore`):
/// a fast object that crosses the ray now but was further than its radius
/// from the ray's line then is not hit. A query of one object has no such
/// test.
#[test]
fn rays_test_the_core_at_the_start_of_its_psi_first() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let mover = ball(&mut world, 1, 1.0, Vector::new(10.0, 0.0, 0.0));
    world.add_to_velocity(mover, Vector::new(0.0, 0.0, 30.0));
    step(&mut world, &mut NoControllers, &mut random, 0.0999);
    let now = world.transform(mover).unwrap().0;
    let then = world.core_of(mover).unwrap().m_world_f_core_last_psi.vv;
    assert!(now.z - then[2] > 2.5, "now {now:?} then {then:?}");
    // A ray along x through the ball's centre now misses the sphere then.
    let from = Vector::new(0.0, now.y, now.z);
    let to = Vector::new(20.0, now.y, now.z);
    assert!(world.find_ray_collisions(from, to, 8).is_empty());
    assert_eq!(world.find_ray_intersect(mover, from, to, 4).len(), 1);
}

/// IVP's ray solver needs a face that faces the ray with the start in front
/// of it, and its ball test returns when the start is inside: a ray never
/// hits the object it starts in, and goes on to the next one.
#[test]
fn rays_do_not_hit_the_body_they_start_in() {
    let mut world = PhysicsWorld::new(1, &constants());
    let _around = ball(&mut world, 1, 2.0, Vector::new(1.0, 0.0, 0.0));
    let _next = ball(&mut world, 2, 1.0, Vector::new(10.0, 0.0, 0.0));
    let hits = world.find_ray_collisions(Vector::ZERO, Vector::new(100.0, 0.0, 0.0), 8);
    assert_eq!(hits.iter().map(|h| h.user_key).collect::<Vec<_>>(), vec![2]);
    let event = world
        .generate_beam_collision(&BeamQuery {
            user_key: 7,
            start: Vector::ZERO,
            direction: Vector::new(1.0, 0.0, 0.0),
            length: 50.0,
            collision_group: Vec::new(),
            velocity: Vector::new(600.0, 0.0, 0.0),
        })
        .unwrap();
    assert_eq!(event.object_a, 2);
    assert_eq!(world.take_beam_starts_inside(), vec![1]);
    assert!(world.take_beam_starts_inside().is_empty());
}

#[test]
fn attach_and_detach_rebuild_the_compound() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let parent = ball(&mut world, 1, 2.0, Vector::ZERO);
    let child = ball(&mut world, 2, 0.5, Vector::new(0.0, 3.0, 0.0));
    world.attach(parent, child);
    assert_eq!(world.mass(child), Some(10.0));
    world.add_to_velocity(parent, Vector::new(10.0, 0.0, 0.0));
    for _ in 0..4 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
    }
    let (pp, _) = world.transform(parent).unwrap();
    let (cp, _) = world.transform(child).unwrap();
    assert!(
        (cp.x - pp.x).abs() < 1e-4 && (cp.y - 3.0).abs() < 1e-4,
        "{pp:?} {cp:?}"
    );
    assert_eq!(world.moving_object_count(), 2);
    let detached = world
        .detach(
            child,
            &DetachParms {
                linear_damping: 0.0,
                angular_damping: Vector::ZERO,
                name: Vec::new(),
                mass: 1.0,
                inertia: None,
            },
        )
        .unwrap();
    assert!(!world.contains(child));
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    assert_eq!(world.mass(detached), Some(1.0));
    assert!((world.velocity(detached, true).x - 10.0).abs() < 1e-4);
    world.destroy_body(detached);
    assert_eq!(world.moving_objects(), &[parent]);
}

#[test]
fn golems_hold_and_follow_their_targets() {
    let c = constants();
    let mut world = PhysicsWorld::new(1, &c);
    let mut random = IvpRandom::default();
    let part = ball(&mut world, 1, 1.0, Vector::ZERO);
    world.attach_golem(part, &GolemParms::for_part(&c));
    let now = world.current_time();
    world.golem_set_target_position(part, Vector::new(1.0, 0.0, 0.0), Vector::ZERO, now);
    world.golem_set_target_quaternion(part, Quaternion::IDENTITY, now, None, 0.0);
    for _ in 0..30 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
    }
    let (p, _) = world.transform(part).unwrap();
    assert!((p.x - 1.0).abs() < 0.05, "{p:?}");
    // A target beyond GOLEM_MAX_DELTA_POSITION is reached by beaming.
    let now = world.current_time();
    world.golem_set_target_position(part, Vector::new(100.0, 0.0, 0.0), Vector::ZERO, now);
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    assert!((world.transform(part).unwrap().0.x - 100.0).abs() < 1e-3);
}

#[test]
fn remote_correction_follows_the_samples() {
    let c = constants();
    let mut world = PhysicsWorld::new(1, &c);
    let mut random = IvpRandom::default();
    let remote = ball(&mut world, 1, 1.0, Vector::ZERO);
    world.rc_begin(
        remote,
        &c,
        Vector::ZERO,
        Vector::new(10.0, 0.0, 0.0),
        Quaternion::IDENTITY,
        Vector::ZERO,
    );
    world.rc_set(
        remote,
        Vector::new(1.0, 0.0, 0.0),
        Quaternion::IDENTITY,
        0.1,
    );
    assert!(world.remote_simulation(remote).is_some());
    for _ in 0..5 {
        step(&mut world, &mut NoControllers, &mut random, 0.05);
    }
    let (p, _) = world.transform(remote).unwrap();
    assert!(p.x > 1.0, "{p:?}");
    assert_eq!(
        world.velocity(remote, false),
        world.remote_simulation(remote).unwrap().velocity
    );
    world.rc_end(remote);
    assert!(world.remote_simulation(remote).is_none());
}

#[test]
fn facade_setters() {
    let mut world = PhysicsWorld::new(3, &constants());
    let mut random = IvpRandom::default();
    let h = ball(&mut world, 1, 1.0, Vector::ZERO);
    assert_eq!(world.system_id(), 3);
    world.set_mass(h, 20.0);
    assert_eq!(world.mass(h), Some(20.0));
    assert_eq!(world.moment_of_inertia(h), Some(Vector::new(4.0, 4.0, 4.0)));
    world.set_moment_of_inertia(h, Vector::new(1.0, 2.0, 3.0));
    world.linear_impulse(h, Vector::new(1.0, 0.0, 0.0), 20.0);
    world.angular_impulse(h, Vector::new(0.0, 0.0, 3.0), 1.0);
    world.angular_impulse_os(h, Vector::new(1.0, 0.0, 0.0), 1.0);
    world.add_to_angular_velocity_os(h, Vector::new(0.0, 1.0, 0.0));
    world.add_impulse_at_point(h, Vector::new(0.0, 20.0, 0.0), Vector::new(1.0, 0.0, 0.0));
    step(&mut world, &mut NoControllers, &mut random, 0.05);
    let v = world.velocity(h, true);
    assert!(
        (v.x - 1.0).abs() < 1e-6 && (v.y - 1.0).abs() < 1e-6,
        "{v:?}"
    );
    let w = world.angular_velocity_os(h);
    assert!(w.x > 0.0 && w.y > 0.0 && w.z > 0.0, "{w:?}");
    assert!(world.center_of_mass(h).is_some());
    world.deactivate(h);
    assert_eq!(world.moving_object_count(), 0);
    world.destroy_body(h);
    assert!(!world.contains(h));
}

#[test]
fn bodies_from_compact_surfaces_and_the_default_part() {
    let bytes = include_bytes!("../../../tests/fixtures/oracle/sur/multi.sur");
    let loaded = crate::sur::load(bytes);
    let mut world = PhysicsWorld::new(1, &constants());
    for part in loaded.parts.values() {
        let Some(Ok(surface)) = part.compact_surface() else {
            continue;
        };
        let geometry = Geometry::from_surface(&surface);
        let h = world.create_body(BodyDesc {
            user_key: 5,
            geometry,
            parms: parms(100.0, b"5"),
            position: Vector::ZERO,
            orientation: Matrix::IDENTITY,
            pin_mass_center: false,
        });
        assert!(world.core(h).unwrap().upper_limit_radius >= 0.0);
    }
    let h = world.create_body(BodyDesc {
        user_key: 6,
        geometry: Geometry::default_part(),
        parms: CreateParms {
            inertia: Some(Vector::new(1.0, 2.0, 3.0)),
            ..parms(2.0, b"6")
        },
        position: Vector::new(1.0, 2.0, 3.0),
        orientation: Matrix::IDENTITY,
        pin_mass_center: false,
    });
    assert_eq!(world.moment_of_inertia(h), Some(Vector::new(1.0, 2.0, 3.0)));
    assert_eq!(world.transform(h).unwrap().0, Vector::new(1.0, 2.0, 3.0));
    assert_eq!(world.center_of_mass(h), Some(Vector::new(1.0, 2.0, 3.25)));
    let tiny = world.create_body(BodyDesc {
        user_key: 7,
        geometry: Geometry::default_part(),
        parms: parms(0.0, b"7"),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        pin_mass_center: true,
    });
    assert_eq!(
        world.mass(tiny),
        Some(1.0),
        "a mass below the epsilon becomes 1"
    );
}

#[test]
fn the_game_filter_reads_the_client_classes() {
    let run = |class_a: u32| {
        let mut world = PhysicsWorld::new(1, &constants());
        let mut random = IvpRandom::default();
        let a = ball(&mut world, 1, 1.0, Vector::new(-3.0, 0.0, 0.0));
        let b = ball(&mut world, 2, 1.0, Vector::new(3.0, 0.0, 0.0));
        world.set_client_class(a, class_a);
        world.set_client_class(b, 0x503);
        world.set_collision_filter(Some(|a, b| a & 0x27 == 0x27 || b & 0x27 == 0x27));
        world.add_to_velocity(a, Vector::new(40.0, 0.0, 0.0));
        let mut events = 0;
        for _ in 0..10 {
            step(&mut world, &mut NoControllers, &mut random, 0.05);
            events += world.collisions().len();
        }
        events
    };
    assert_eq!(run(0x503), 0, "two ships pass through each other");
    assert_eq!(run(0xa7), 1, "a missile hits the ship");
}

/// A box ledge (`part`) of half size `half` about `center`: twelve
/// triangles wound so that each one's Hesse vector points out, with every
/// edge's opposite resolved.
fn box_ledge(part: i32, center: [f32; 3], half: f32) -> crate::sur::CompactLedge {
    use crate::sur::{CompactEdge, CompactLedge, CompactTriangle, EdgeRef, PolyPoint};
    let corner = |i: usize| {
        let s = |bit: usize| if i & bit != 0 { half } else { -half };
        [center[0] + s(1), center[1] + s(2), center[2] + s(4)]
    };
    // Per face: the axis, the side and its four corners in a loop.
    let faces: [(usize, f32, [usize; 4]); 6] = [
        (0, -1.0, [0, 2, 6, 4]),
        (0, 1.0, [1, 3, 7, 5]),
        (1, -1.0, [0, 1, 5, 4]),
        (1, 1.0, [2, 3, 7, 6]),
        (2, -1.0, [0, 1, 3, 2]),
        (2, 1.0, [4, 5, 7, 6]),
    ];
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for (axis, side, q) in faces {
        for mut t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
            let (p0, p1, p2) = (corner(t[0]), corner(t[1]), corner(t[2]));
            let a = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
            let b = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
            let n = [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ];
            if n[axis] * side < 0.0 {
                t.swap(1, 2);
            }
            tris.push(t);
        }
    }
    let opposite = |from: usize, to: usize| {
        for (ti, t) in tris.iter().enumerate() {
            for k in 0..3 {
                if t[k] == to && t[(k + 1) % 3] == from {
                    return EdgeRef {
                        triangle: ti,
                        edge: k as u8,
                    };
                }
            }
        }
        panic!("open box");
    };
    let triangles = tris
        .iter()
        .enumerate()
        .map(|(ti, t)| CompactTriangle {
            tri_info: ti as u32,
            edges: [0, 1, 2].map(|k| CompactEdge {
                data: t[k] as u32,
                opposite: opposite(t[k], t[(k + 1) % 3]),
            }),
        })
        .collect();
    CompactLedge {
        offset: 0,
        point_offset: 0,
        client_data: part,
        size_and_flags: 0,
        unknown_0x0e: 0,
        triangles,
        points: (0..8)
            .map(|i| PolyPoint {
                position: Vector::from_words(corner(i)),
                hesse_val: 0.0,
            })
            .collect(),
    }
}

/// Two boxes of side 20, part 1 about the origin and part 2 about
/// (-30, 0, 0), under one ledge-tree root.
fn two_box_surface() -> crate::sur::CompactSurface {
    use crate::sur::{CompactSurface, LedgeTreeNode};
    let node = |center: [f32; 3], radius: f32, sons: Option<(usize, usize)>, ledge| LedgeTreeNode {
        offset: 0,
        offset_right_node: i32::from(sons.is_some()) * 28,
        offset_compact_ledge: 0,
        center: Vector::from_words(center),
        radius,
        box_sizes: [0; 3],
        free_0: 0,
        left: sons.map(|s| s.0),
        right: sons.map(|s| s.1),
        ledge,
    };
    CompactSurface {
        mass_center: Vector::new(-15.0, 0.0, 0.0),
        rotation_inertia: Vector::new(1.0, 1.0, 1.0),
        upper_limit_radius: 35.0,
        max_deviation_and_size: 0,
        offset_ledgetree_root: 0,
        nodes: vec![
            node([-15.0, 0.0, 0.0], 35.0, Some((1, 2)), None),
            node([0.0, 0.0, 0.0], 17.4, None, Some(0)),
            node([-30.0, 0.0, 0.0], 17.4, None, Some(1)),
        ],
        ledges: vec![
            box_ledge(1, [0.0, 0.0, 0.0], 10.0),
            box_ledge(2, [-30.0, 0.0, 0.0], 10.0),
        ],
    }
}

fn vsub(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn vadd(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn vlen(a: Vector) -> f32 {
    (a.x * a.x + a.y * a.y + a.z * a.z).sqrt()
}

/// A ray against a compact surface walks IVP's ledges
/// (`check_ray_against_compact_ledge_os`): it hits the face it crosses
/// whatever its length and at the same point, so a bullet's short ray
/// each frame hits the face on the frame it crosses it. Parts behind come
/// after the nearest; a detached part is skipped; a ray that starts in a
/// ledge passes out of it.
#[test]
fn rays_walk_a_compact_surfaces_ledges() {
    let mut world = PhysicsWorld::new(1, &constants());
    let origin = Vector::new(3600.0, 1000.0, -21000.0);
    // A quarter turn about y: the object's +z is the world's +x.
    let orientation = Matrix::from_words([0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0]);
    let station = world.create_body(BodyDesc {
        user_key: 9,
        geometry: Geometry::from_surface(&two_box_surface()),
        parms: parms(0.0, b"9"),
        position: origin,
        orientation,
        pin_mass_center: false,
    });
    let (rows, _) = world.object_matrix(station).unwrap();
    let to_world = |p: [f32; 3]| {
        let m = rows;
        Vector::new(
            m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + origin.x,
            m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + origin.y,
            m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + origin.z,
        )
    };
    // Along the object's -x, slightly askew, from 60 out.
    let dir_os = {
        let d = [-1.0f32, 0.1, 0.05];
        let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        d.map(|c| c / n)
    };
    let along = |s: f32| vsub(to_world(dir_os.map(|c| c * s)), to_world([0.0; 3]));
    let from = to_world([60.0, -6.0, -3.0]);
    let at = |s: f32| vadd(from, along(s));

    // A hit for each ledge the ray enters, nearest first (PT296): the ray
    // solver tests every ledge of the tree it reaches
    // (`ivp_ray_solver.cpp:552`) and adds a hit of its own for each one it
    // enters (`add_hit_object`, `:434`, `:510`, `:571-589`: a new entry of
    // the min hash, whatever object it is of); `FindRayCollisions` then
    // takes them in the order of their distance
    // (`common_physicalsystem.cpp:724-767`).
    let long = world.find_ray_collisions(from, at(200.0), 8);
    let parts: Vec<_> = long.iter().map(|h| h.part_id).collect();
    assert_eq!(parts, [1, 2], "{long:?}");
    assert!((long[1].distance - 80.0 * (1.0f32 + 0.01 + 0.0025).sqrt()).abs() < 0.01);
    assert_eq!(world.find_ray_collisions(from, at(200.0), 1), long[..1]);
    let d = long[0].distance;
    assert!(
        (d - 50.0 * (1.0f32 + 0.01 + 0.0025).sqrt()).abs() < 0.01,
        "{d}"
    );
    let normal = long[0].normal;
    let out = vsub(to_world([1.0, 0.0, 0.0]), to_world([0.0; 3]));
    assert!(vlen(vsub(normal, out)) < 1e-4, "{normal:?} {out:?}");

    let mut length = d - 0.5;
    while length < d + 20.0 {
        let hits = world.find_ray_collisions(from, at(length), 8);
        if length < d - 0.01 {
            assert!(hits.is_empty(), "length {length}: {hits:?}");
        } else if length > d + 0.01 {
            assert_eq!(hits.len(), 1, "length {length}: {hits:?}");
            assert!((hits[0].distance - d).abs() < 0.01, "{length}: {hits:?}");
            assert!(vlen(vsub(hits[0].point, long[0].point)) < 0.01);
        }
        length += 0.0731;
    }

    // A bullet's 3.634 steps: the one step across the face hits it.
    let mut crossings = 0;
    let mut s = 0.0f32;
    while s < d + 10.0 {
        let hits = world.find_ray_collisions(at(s), at(s + 3.634), 8);
        if s < d && s + 3.634 > d {
            crossings += 1;
            assert_eq!(hits.len(), 1, "step from {s}");
            assert_eq!(hits[0].part_id, 1);
        } else if s + 3.634 < d {
            assert!(hits.is_empty(), "step from {s}: {hits:?}");
        }
        s += 3.634;
    }
    assert_eq!(crossings, 1);

    // Part 1 detached: the ray goes on to part 2.
    world.set_part_attached(station, 1, false);
    let behind = world.find_ray_collisions(from, at(200.0), 8);
    assert_eq!(behind[0].part_id, 2);
    assert!((behind[0].distance - 80.0 * (1.0f32 + 0.01 + 0.0025).sqrt()).abs() < 0.01);
    world.set_part_attached(station, 1, true);

    // From inside part 1 the beam passes out of it and hits part 2.
    let event = world
        .generate_beam_collision(&BeamQuery {
            user_key: 7,
            start: to_world([0.0, 0.0, 0.0]),
            direction: along(1.0),
            length: 30.0,
            collision_group: Vec::new(),
            velocity: Vector::ZERO,
        })
        .unwrap();
    assert_eq!((event.object_a, event.part_id_a), (9, 2));
    assert_eq!(world.take_beam_starts_inside(), vec![9]);
}

/// A body beamed into another, so the pair starts the next PSI already
/// overlapping, takes no impact while the pair overlaps (IVP resolves only
/// approaching mindists); a body that reaches another by moving still does.
#[test]
fn a_body_beamed_into_another_takes_no_impact() {
    let mut world = PhysicsWorld::new(1, &constants());
    let mut random = IvpRandom::default();
    let rock = ball(&mut world, 1, 2.0, Vector::new(100.0, 0.0, 0.0));
    let _wall = ball(&mut world, 2, 2.0, Vector::new(0.0, 0.0, 0.0));
    world.beam(rock, Vector::new(3.0, 0.0, 0.0), &Matrix::IDENTITY, true);
    world.add_to_velocity(rock, Vector::new(-5.0, 0.0, 0.0));
    // Not in its first PSI, nor in the next ones while the pair overlaps.
    for _ in 0..3 {
        step(&mut world, &mut NoControllers, &mut random, 1.0 / 30.0);
        assert_eq!(world.velocity(rock, true), Vector::new(-5.0, 0.0, 0.0));
        assert!(world.collisions().is_empty());
    }

    let mut world = PhysicsWorld::new(1, &constants());
    let mover = ball(&mut world, 1, 2.0, Vector::new(4.1, 0.0, 0.0));
    let _wall = ball(&mut world, 2, 2.0, Vector::new(0.0, 0.0, 0.0));
    world.add_to_velocity(mover, Vector::new(-5.0, 0.0, 0.0));
    for _ in 0..3 {
        step(&mut world, &mut NoControllers, &mut random, 1.0 / 30.0);
    }
    assert!(
        world.velocity(mover, true).x > -5.0,
        "the moving pair still collides"
    );
}

/// `PhySys_GetBodyRadius`: an attached phantom widens the core's radius
/// but not the body's own, a polygon's surface radius about its mass
/// centre (a guided munition's proximity fuse, PT48).
#[test]
fn a_phantom_widens_the_core_not_the_body() {
    let mut world = PhysicsWorld::new(1, &constants());
    let crate_body = world.create_body(BodyDesc {
        user_key: 7,
        geometry: Geometry::cuboid(Vector::new(-1.0, -1.0, -1.0), Vector::new(1.0, 1.0, 1.0)),
        parms: parms(10.0, b"7"),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        pin_mass_center: false,
    });
    let own = world.body_radius(crate_body).unwrap();
    assert!((own - 3.0f32.sqrt()).abs() < 1e-4, "{own}");
    assert_eq!(world.core(crate_body).unwrap().upper_limit_radius, own);
    assert!(!world.has_attached_phantom(crate_body));
    let fuse = world.create_phantom(PhantomDesc {
        geometry: Geometry::ball(4.0),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        name: Vec::new(),
        listener: true,
    });
    assert!(world.attach_phantom(fuse, crate_body, Vector::ZERO));
    assert!(world.has_attached_phantom(crate_body));
    assert_eq!(world.core(crate_body).unwrap().upper_limit_radius, 4.0);
    assert_eq!(world.body_radius(crate_body), Some(own));
}
