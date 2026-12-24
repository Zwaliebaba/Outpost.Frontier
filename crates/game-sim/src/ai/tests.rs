//! The behaviour manager and the simple behaviours over a one-ship world.

use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;

use super::behavior::{DirectiveOp, DrasticEvadeOp, LaunchOp, ids};
use super::manager::BehaviorManager;
use super::state_graph::{BEHAVIOR_COUNT, GraphType, StateGraph, StateGraphDb};
use super::world::{
    AiCommand, AiRand, AiWorld, MotionModel, ObjectView, RayContact, SpatialQueries, StrafeDir,
    class,
};

/// One ship that follows its commands.
struct OneShip {
    ship: ObjectView,
    rand: CrtRand,
    commands: Vec<AiCommand<u32>>,
    flee: Option<super::content::FleeAnswer>,
    /// The other objects, which the ship sees and hates.
    others: Vec<ObjectView>,
}

impl OneShip {
    fn new() -> Self {
        Self {
            ship: ObjectView {
                id: 7,
                class: class::SHIP,
                type_flags: 0x1_0000,
                orientation: Matrix::IDENTITY,
                throttle: Some(0.0),
                axis_throttle: Some(Vector::ZERO),
                nudge: Some(Vector::ZERO),
                strafe: Some(StrafeDir::None),
                cruise: Some((false, false)),
                thrusters: Some(false),
                ..ObjectView::default()
            },
            rand: CrtRand::with_seed(1),
            commands: Vec::new(),
            flee: None,
            others: Vec::new(),
        }
    }
}

impl AiWorld for OneShip {
    type Handle = u32;

    fn content_answer(&self, _h: u32) -> Option<super::content::FleeAnswer> {
        self.flee
    }

    fn inspect(&self, h: u32) -> Option<ObjectView> {
        std::iter::once(&self.ship)
            .chain(&self.others)
            .find(|v| v.id == h)
            .cloned()
    }

    fn handle_of(&self, id: u32) -> Option<u32> {
        self.inspect(id).map(|v| v.id)
    }

    fn system_objects(&self, _system: u32, _class_mask: u32) -> Vec<u32> {
        vec![self.ship.id]
    }

    fn attitude(&self, _from: u32, _to: u32) -> Option<f32> {
        None
    }

    fn attitude_symmetrical(&self, _from: u32, to: u32) -> Option<(f32, f32)> {
        self.others
            .iter()
            .any(|v| v.id == to)
            .then_some((-1.0, -1.0))
    }

    fn scan_list(&mut self, _h: u32, _mask: u32, _keep: bool) -> Option<Vec<u32>> {
        Some(self.others.iter().map(|v| v.id).collect())
    }

    fn hardpoint(&self, _h: u32, _name: &[u8]) -> Option<(Vector, Matrix)> {
        None
    }

    fn motion(&self, _h: u32) -> Option<Box<dyn MotionModel + '_>> {
        None
    }

    fn system_of(&self, _h: u32) -> Option<u32> {
        Some(1)
    }

    fn command(&mut self, _h: u32, command: AiCommand<u32>) -> i32 {
        match &command {
            AiCommand::SetThrottle(t) => self.ship.throttle = Some(*t),
            AiCommand::SetNudge(n) => self.ship.nudge = Some(*n),
            AiCommand::SetTarget { target, .. } => self.ship.target = *target,
            AiCommand::EngageCruise { engage, .. } => self.ship.cruise = Some((*engage, false)),
            _ => {}
        }
        self.commands.push(command);
        0
    }
}

impl SpatialQueries for OneShip {
    fn find_ray_collisions(&self, _: u32, _: Vector, _: Vector, _: usize) -> Vec<RayContact> {
        Vec::new()
    }

    fn find_ray_intersect(
        &self,
        _: u32,
        _: u32,
        _: Vector,
        _: Vector,
        _: usize,
    ) -> Vec<RayContact> {
        Vec::new()
    }

    fn find_sphere_collisions(&self, _: u32, _: Vector, _: f32, _: usize) -> Vec<u32> {
        Vec::new()
    }
}

impl AiRand for OneShip {
    fn rand(&mut self) -> i32 {
        self.rand.rand()
    }
}

/// Graph 0 empty; graph 1 `FIGHTER` with idle → delay at weight 1.
fn graphs() -> StateGraphDb {
    let empty = StateGraph {
        id: 0,
        kind: GraphType::Leader,
        name: b"NOTHING".to_vec(),
        weights: [[0.0; BEHAVIOR_COUNT]; BEHAVIOR_COUNT],
    };
    let mut fighter = StateGraph {
        id: 1,
        name: b"FIGHTER".to_vec(),
        ..empty.clone()
    };
    fighter.weights[6][20] = 0.5;
    StateGraphDb {
        graphs: vec![empty, fighter],
    }
}

fn manager(world: &mut OneShip) -> BehaviorManager<OneShip> {
    let mut m = BehaviorManager::new(world, 7);
    let db = graphs();
    m.set_state_graph(world, 7, &db, 0, false);
    m.set_state_graph(world, 7, &db, 1, false);
    m
}

#[test]
fn construction_draws_the_scan_phase_then_three_phases_and_falls_back_to_idle() {
    let mut world = OneShip::new();
    let mut rand = CrtRand::with_seed(1);
    // The pathfinder's constructor draws its three phase offsets first.
    let (p0, p1, p2) = (rand.rand(), rand.rand(), rand.rand());
    // Then `InitSystemManager`: no guns, so only the scan phase.
    let scan = rand.rand();
    let (a, b, c) = (rand.rand(), rand.rand(), rand.rand());
    let m = manager(&mut world);
    let phase =
        |r: i32, p: f32| (f64::from(r as f32) * f64::from(1.0f32 / 32768.0) * f64::from(p)) as f32;
    assert_eq!(m.state.sys.guns.scan_timer, phase(scan, 1.0));
    assert_eq!(m.state.timer_a, phase(a, 3.0));
    assert_eq!(m.state.timer_b, phase(b, 0.2));
    assert_eq!(m.state.attack_override_timer, phase(c, 1.0));
    assert_eq!(m.state.pathfind.timer_1e0, phase(p0, 1.0));
    assert_eq!(m.state.pathfind.timer_1e8, phase(p1, 0.5));
    assert_eq!(m.state.pathfind.timer_20c, phase(p2, 0.1));
    assert_eq!(m.state.behavior, ids::IDLE);
    assert_eq!(m.state.state_graph_id(), 1);
    assert_eq!(m.state.directive, [0, 0, 0]);
    assert_eq!(m.state.f120, ids::IDLE);
}

#[test]
fn idle_stops_the_ship_every_tick() {
    let mut world = OneShip::new();
    let mut m = manager(&mut world);
    world.commands.clear();
    m.update_behavior_tick(&mut world, 7, 1.0 / 30.0);
    // Idle resets timer A and re-evaluates every tick: the delay's poll
    // (1) keeps its weight; one draw picks it.
    assert_eq!(m.state.timer_a, 0.0);
    assert_eq!(m.state.scores[0].behavior, ids::DELAY);
    // A delay of 0 finishes in its first tick, back to idle.
    assert_eq!(m.state.behavior, ids::IDLE);
    assert_eq!(m.state.completed, vec![(ids::DELAY, 0)]);
    assert!(
        world
            .commands
            .iter()
            .all(|c| matches!(c, AiCommand::SetThrottle(t) if *t == 0.0)),
        "{:?}",
        world.commands
    );
}

#[test]
fn a_delay_directive_finishes() {
    let mut world = OneShip::new();
    let mut m = manager(&mut world);
    assert_eq!(
        m.submit_directive(&mut world, 7, &DirectiveOp::Delay(0.5), 0),
        1
    );
    assert_eq!(m.state.behavior, ids::DELAY);
    assert_eq!(m.state.directive, [1, 0, ids::DELAY]);
    assert_eq!(m.submit_directive(&mut world, 7, &DirectiveOp::Idle, 0), 2);
    for _ in 0..60 {
        m.update_behavior_tick(&mut world, 7, 1.0 / 30.0);
        if m.state.directive[0] == 0 {
            break;
        }
    }
    assert_eq!(m.state.directive[0], 0);
    assert_eq!(m.state.completed, vec![(ids::DELAY, 0)]);
    assert_eq!(m.state.f11c, -1);
}

#[test]
fn drastic_evade_nudges_for_its_duration() {
    let mut world = OneShip::new();
    let mut m = manager(&mut world);
    let op = DirectiveOp::DrasticEvade(DrasticEvadeOp {
        threat: 0,
        words_10: [1.0f32.to_bits(), (-1.0f32).to_bits(), 0],
        duration: 0.3,
        words_20: [0; 4],
    });
    assert_eq!(m.submit_directive(&mut world, 7, &op, 0), 1);
    world.commands.clear();
    for _ in 0..30 {
        m.update_behavior_tick(&mut world, 7, 0.1);
    }
    assert!(
        world
            .commands
            .contains(&AiCommand::SetNudge(Vector::new(1.0, -1.0, 0.0)))
    );
    assert!(world.commands.contains(&AiCommand::SetNudge(Vector::ZERO)));
}

#[test]
fn cancel_returns_to_the_fallback() {
    let mut world = OneShip::new();
    let mut m = manager(&mut world);
    let launch = DirectiveOp::Launch(LaunchOp {
        launch_object: 7,
        index: 0,
        terminal: 1,
    });
    assert_eq!(m.submit_directive(&mut world, 7, &launch, 0), 1);
    assert_eq!(m.state.behavior, ids::LAUNCH);
    assert!(m.is_ported(ids::LAUNCH));
    assert_eq!(
        m.submit_directive(&mut world, 7, &DirectiveOp::Cancel, 0),
        1
    );
    assert_eq!(m.state.behavior, ids::IDLE);
    assert_eq!(m.state.directive, [0, 0, 0]);
}

#[test]
fn maneuvers_and_sensitivity() {
    let mut world = OneShip::new();
    let mut m = manager(&mut world);
    assert!(!m.enable_maneuver(-1, false));
    assert!(m.enable_maneuver(3, false));
    assert_eq!(m.state.maneuver_mask, 1 << 4);
    // `2 << 31` is 0 in 32 bits: manoeuvre 31 has no bit.
    assert!(m.enable_maneuver(31, false));
    assert_eq!(m.state.maneuver_mask, 1 << 4);
    m.set_turn_sensitivity(2.0);
    assert_eq!(
        m.state.turn_sensitivity,
        (1.0f64 - f64::from(0.9f32)) as f32
    );
    assert_eq!(m.set_directive_priority(1), 3);
}

/// A leader (7) with two formation followers (8, 9), for the
/// notifications (D195).
struct Formation {
    ships: Vec<ObjectView>,
    rand: CrtRand,
}

impl Formation {
    fn new() -> Self {
        let ship = |id: u32, followers: Vec<u32>| ObjectView {
            id,
            class: class::SHIP,
            type_flags: 0x1_0000,
            orientation: Matrix::IDENTITY,
            throttle: Some(0.0),
            axis_throttle: Some(Vector::ZERO),
            nudge: Some(Vector::ZERO),
            strafe: Some(StrafeDir::None),
            cruise: Some((false, false)),
            thrusters: Some(false),
            formation_followers: followers,
            ..ObjectView::default()
        };
        Self {
            ships: vec![
                ship(7, vec![8, 9]),
                ship(8, Vec::new()),
                ship(9, Vec::new()),
            ],
            rand: CrtRand::with_seed(2),
        }
    }
}

impl AiWorld for Formation {
    type Handle = u32;

    fn inspect(&self, h: u32) -> Option<ObjectView> {
        self.ships.iter().find(|s| s.id == h).cloned()
    }

    fn handle_of(&self, id: u32) -> Option<u32> {
        self.ships.iter().any(|s| s.id == id).then_some(id)
    }

    fn system_objects(&self, _system: u32, _class_mask: u32) -> Vec<u32> {
        self.ships.iter().map(|s| s.id).collect()
    }

    fn attitude(&self, _from: u32, _to: u32) -> Option<f32> {
        None
    }

    fn attitude_symmetrical(&self, _from: u32, _to: u32) -> Option<(f32, f32)> {
        None
    }

    fn hardpoint(&self, _h: u32, _name: &[u8]) -> Option<(Vector, Matrix)> {
        None
    }

    fn motion(&self, _h: u32) -> Option<Box<dyn MotionModel + '_>> {
        None
    }

    fn system_of(&self, _h: u32) -> Option<u32> {
        Some(1)
    }

    fn command(&mut self, _h: u32, _command: AiCommand<u32>) -> i32 {
        0
    }
}

impl SpatialQueries for Formation {
    fn find_ray_collisions(&self, _: u32, _: Vector, _: Vector, _: usize) -> Vec<RayContact> {
        Vec::new()
    }

    fn find_ray_intersect(
        &self,
        _: u32,
        _: u32,
        _: Vector,
        _: Vector,
        _: usize,
    ) -> Vec<RayContact> {
        Vec::new()
    }

    fn find_sphere_collisions(&self, _: u32, _: Vector, _: f32, _: usize) -> Vec<u32> {
        Vec::new()
    }
}

impl AiRand for Formation {
    fn rand(&mut self) -> i32 {
        self.rand.rand()
    }
}

#[test]
fn notifications_reach_the_followers_in_order() {
    let mut world = Formation::new();
    let mut managers: Vec<BehaviorManager<Formation>> = [7, 8, 9]
        .into_iter()
        .map(|id| BehaviorManager::new(&mut world, id))
        .collect();
    // The leader tells its followers to force the attack (2) now: one
    // notification each, in follower order, for the world to deliver.
    managers[0].queue_notification(&mut world, 7, Some(7), 2, 0.0);
    let out: Vec<(u32, u32)> = managers[0]
        .state
        .outbox
        .drain(..)
        .map(|n| (n.target, n.extra))
        .collect();
    assert_eq!(out, [(8, 2), (9, 2)]);
    for (target, extra) in out {
        let k = usize::try_from(target - 7).unwrap_or(0);
        managers[k].receive_notification(&mut world, target, extra);
    }
    assert!(managers[1].state.sys.formation.force_attack);
    assert!(managers[2].state.sys.formation.force_attack);

    // A follower notifying its leader's followers reaches itself at once
    // (inside its own call, as the reference does) and the other one
    // through the outbox.
    managers[1].queue_notification(&mut world, 8, Some(7), 1, 0.0);
    assert!(!managers[1].state.sys.formation.force_attack);
    let out: Vec<(u32, u32)> = managers[1]
        .state
        .outbox
        .drain(..)
        .map(|n| (n.target, n.extra))
        .collect();
    assert_eq!(out, [(9, 1)]);

    // 3 on the leader: its own followers get 1.
    managers[0].receive_notification(&mut world, 7, 3);
    let out: Vec<(u32, u32)> = managers[0]
        .state
        .outbox
        .drain(..)
        .map(|n| (n.target, n.extra))
        .collect();
    assert_eq!(out, [(8, 1), (9, 1)]);

    // A queued notification waits for its time and then runs as above.
    managers[0].queue_notification(&mut world, 7, Some(7), 2, 0.05);
    assert!(managers[0].state.outbox.is_empty());
    managers[0].state.state_graph = None;
    managers[0].update_behavior_tick(&mut world, 7, 0.1);
    assert_eq!(managers[0].state.outbox.len(), 2);
    assert!(managers[0].state.notifications.is_empty());
}

#[test]
fn a_damaged_ship_flees_through_the_goto_behaviour() {
    use super::goto::GotoBehavior;
    let mut world = OneShip::new();
    world.ship.hit_points = (10.0, 100.0);
    world.ship.center = Vector::new(5.0, 6.0, 7.0);
    let mut m = BehaviorManager::new(&mut world, 7);
    let mut db = graphs();
    db.graphs[1].weights[6][ids::FLEE as usize] = 1.0;
    m.set_state_graph(&mut world, 7, &db, 1, false);
    let mut p = m.state.personality;
    p.job.flee_when_hull_damaged_percent = 0.5;
    m.set_personality(&mut world, 7, p);
    m.update_behavior_tick(&mut world, 7, 0.25);
    // The poll is certain (0): no draw picks; the first tick hands the
    // ship to the goto behaviour with the fallback destination.
    assert_eq!(m.state.behavior, ids::FLEE);
    assert!(m.is_ported(ids::FLEE));
    let goto = m
        .behavior(ids::GOTO)
        .and_then(|b| b.as_any())
        .and_then(|a| a.downcast_ref::<GotoBehavior>())
        .map(|g| g.op.clone());
    let op = goto.unwrap_or_default();
    assert_eq!(op.kind, 1);
    assert_eq!(op.destination, Vector::new(10_005.0, 6.0, 7.0));
    assert_eq!(op.range, 500.0);
    // The flee stays current while the goto runs.
    m.update_behavior_tick(&mut world, 7, 0.25);
    assert_eq!(m.state.behavior, ids::FLEE);
}

/// A flee to a dock takes the dock behaviour over from the directive that
/// runs in it, and hands the directive back when the ship turns to
/// something else (PT178).
#[test]
fn a_flee_to_a_dock_gives_the_dock_directive_back() {
    use super::behavior::{DirectiveOp, DockOp};
    use super::dock::DockBehavior;
    let mut world = OneShip::new();
    world.ship.hit_points = (100.0, 100.0);
    world.others.push(ObjectView {
        id: 22,
        class: class::SOLAR,
        type_flags: 0x100,
        position: Vector::new(0.0, 0.0, -9000.0),
        hit_points: (1.0, 1.0),
        ..ObjectView::default()
    });
    let mut m = BehaviorManager::new(&mut world, 7);
    let mut db = graphs();
    db.graphs[1].weights[6][ids::FLEE as usize] = 1.0;
    m.set_state_graph(&mut world, 7, &db, 1, false);
    m.set_content_callback(Some((1, 0)));
    let mut p = m.state.personality;
    p.job.flee_when_hull_damaged_percent = 0.5;
    m.set_personality(&mut world, 7, p);
    let object = |m: &BehaviorManager<OneShip>| {
        m.behavior(ids::DOCK)
            .and_then(|b| b.as_any())
            .and_then(|a| a.downcast_ref::<DockBehavior>())
            .map(|d| d.op.dock_object)
    };
    let own = DirectiveOp::Dock(DockOp {
        // The only object there is.
        dock_object: 7,
        ..DockOp::default()
    });
    assert_eq!(m.submit_directive(&mut world, 7, &own, 0), 1);
    assert_eq!(object(&m), Some(7));
    world.ship.hit_points = (10.0, 100.0);
    world.flee = Some(super::content::FleeAnswer {
        kind: 2,
        param: 22,
        ..super::content::FleeAnswer::default()
    });
    m.set_current_behavior(&mut world, 7, ids::FLEE, true, None);
    m.update_behavior_tick(&mut world, 7, 0.25);
    assert_eq!(object(&m), Some(22));
    m.set_current_behavior(&mut world, 7, 0, true, None);
    assert_eq!(object(&m), Some(7));
}

/// A ship bound to an object (`StayInRange = <object>`) chooses among its
/// enemies while it is with the object; once the object is gone it chooses
/// none (PT179). On its way back to the object it is not asked.
#[test]
fn a_ship_whose_place_is_gone_chooses_no_target() {
    use super::pathfind::UserZone;
    let mut world = OneShip::new();
    let view = |id: u32, x: f32| ObjectView {
        id,
        class: class::SHIP,
        type_flags: 0x1_0000,
        position: Vector::new(x, 0.0, 0.0),
        center: Vector::new(x, 0.0, 0.0),
        hit_points: (1.0, 1.0),
        ..ObjectView::default()
    };
    world.others = vec![view(8, 300.0), view(9, 10.0)];
    let mut m = BehaviorManager::new(&mut world, 7);
    let mut choose = |world: &mut OneShip, zone: Option<UserZone>| {
        world.ship.target = None;
        let state = &mut m.state;
        state.sys.targets.reset();
        state.sys.targeting = super::target_manager::TargetManager::default();
        state.pathfind.user_zone = zone;
        let p = state.personality;
        state
            .sys
            .update_attack_target_override(world, 7, &p, false, [0; 3], &mut state.pathfind);
        world.ship.target
    };
    let zone = |key: u32, radius: f32, invert: i32| {
        Some(UserZone {
            mode: 2,
            invert,
            target_point: Vector::ZERO,
            radius,
            box_rotation: Matrix::IDENTITY,
            box_center: Vector::ZERO,
            box_half_extent: Vector::ZERO,
            target_key: key,
        })
    };
    let free = choose(&mut world, None);
    assert!(free.is_some());
    // With the object, 10 away of 100; 10 away of 5, going back; without
    // the object, the zone turned round or not.
    assert_eq!(choose(&mut world, zone(9, 100.0, 0)), free);
    assert_eq!(choose(&mut world, zone(9, 5.0, 0)), free);
    assert_eq!(choose(&mut world, zone(77, 100.0, 0)), None);
    assert_eq!(choose(&mut world, zone(77, 100.0, 1)), None);
}

/// PT220: a lane ring with its shield down reads status 0, so an NPC lets it
/// be, whatever its hull has left.
#[test]
fn a_ring_with_its_shield_down_is_no_target() {
    let mut world = OneShip::new();
    let mut m = BehaviorManager::new(&mut world, 7);
    let mut choose = |ring_status: f32| {
        world.others = vec![ObjectView {
            id: 9,
            class: class::SOLAR,
            type_flags: 0x80,
            position: Vector::new(10.0, 0.0, 0.0),
            center: Vector::new(10.0, 0.0, 0.0),
            hit_points: (1000.0, 1000.0),
            ring_status: Some(ring_status),
            ..ObjectView::default()
        }];
        world.ship.target = None;
        let state = &mut m.state;
        state.sys.targets.reset();
        state.sys.targeting = super::target_manager::TargetManager::default();
        let p = state.personality;
        state.sys.update_attack_target_override(
            &mut world,
            7,
            &p,
            false,
            [0; 3],
            &mut state.pathfind,
        );
        world.ship.target
    };
    assert_eq!(choose(1.0), Some(9));
    assert_eq!(choose(0.0), None);
}

/// A cancelled directive drops the follow leader too
/// (`set_current_directive`, `common_behaviormanager.cpp:570`), also when
/// the follow behaviour has lost its own.
#[test]
fn a_cancelled_order_drops_the_follow_leader() {
    let mut world = OneShip::new();
    world.others = vec![ObjectView {
        id: 9,
        class: class::SHIP,
        type_flags: 0x1_0000,
        hit_points: (1.0, 1.0),
        ..ObjectView::default()
    }];
    let mut m = BehaviorManager::new(&mut world, 7);
    let formation = &mut m.state.sys.formation;
    formation.set_follow_leader(&mut world, 7, 7, Some(9));
    formation.leader_suppressed = true;
    m.set_current_directive(&mut world, 7, [0; 3], None);
    assert_eq!(m.state.sys.formation.follow_leader, None);
    assert!(!m.state.sys.formation.leader_suppressed);
}

/// `FaceBehavior`'s slot 21: a target that docks or leaves the system is let
/// go of.
#[test]
fn a_ship_stops_facing_a_target_that_left() {
    use super::behavior::{DockEvent, ids};
    use super::face::FaceBehavior;
    let mut world = OneShip::new();
    let mut m = BehaviorManager::new(&mut world, 7);
    m.state.behavior = ids::FACE;
    let mut watched_after = |ship: u32| {
        let face = m.behavior_mut(ids::FACE).and_then(|b| b.as_any_mut());
        let face = face.and_then(|b| b.downcast_mut::<FaceBehavior>());
        face.expect("the face behaviour").watcher_30 = Some(9);
        let event = DockEvent {
            ship,
            ..DockEvent::default()
        };
        m.dock_event(&mut world, 7, &event);
        let face = m.behavior_mut(ids::FACE).and_then(|b| b.as_any_mut());
        face.and_then(|b| b.downcast_mut::<FaceBehavior>())
            .and_then(|f| f.watcher_30)
    };
    assert_eq!(watched_after(8), Some(9));
    assert_eq!(watched_after(9), None);
}

/// PT225: outside single player a player in formation reads the docking of
/// its leader from the leader itself: its behaviour id and its target,
/// within 1000 m of the player.
#[test]
fn a_docking_leader_is_seen_in_multiplayer() {
    use super::behavior::ids;
    let mut world = OneShip::new();
    world.ship.is_player = true;
    let mut m = BehaviorManager::new(&mut world, 7);
    let mut status = |behavior: i32, distance: f32, kind: u32| {
        world.others = vec![
            ObjectView {
                id: 9,
                class: class::SHIP,
                type_flags: 0x1_0000,
                behavior_id: behavior,
                target: Some(10),
                ..ObjectView::default()
            },
            ObjectView {
                id: 10,
                class: class::SOLAR,
                type_flags: kind,
                position: Vector::new(distance, 0.0, 0.0),
                ..ObjectView::default()
            },
        ];
        m.state.behavior = ids::FORMATION;
        m.state.sys.formation.formation_leader = Some(9);
        m.player_docking_probe(&mut world, 7, 1);
        m.state.docking_port_status
    };
    assert_eq!(status(ids::DOCK, 900.0, 0x20), 1);
    assert_eq!(status(ids::DOCK, 900.0, 0x80), 2);
    assert_eq!(status(ids::DOCK, 1100.0, 0x20), 0);
    assert_eq!(status(ids::GOTO, 900.0, 0x20), 0);
}

/// Slot 11 (PT180): a Go To leaves the mouse the player's ship
/// (`IBehaviorManager`+0x168).
#[test]
fn the_mouse_steers_during_a_go_to() {
    use super::behavior::{DirectiveOp, GotoOp};
    let mut world = OneShip::new();
    world.ship.is_player = true;
    let mut m = BehaviorManager::new(&mut world, 7);
    let op = DirectiveOp::Goto(GotoOp {
        kind: 1,
        destination: Vector::new(0.0, 0.0, -50_000.0),
        range: 100.0,
        ..GotoOp::default()
    });
    assert!(m.set_current_behavior(&mut world, 7, ids::GOTO, true, Some(&op)));
    m.update_behavior_tick(&mut world, 7, 0.1);
    assert_eq!(m.state.behavior, ids::GOTO);
    assert!(m.state.field_168);
}

/// A behaviour that answers `value`, or what its peer `next` answers.
struct Relay {
    base: super::behavior::BehaviorBase,
    next: Option<i32>,
    value: i32,
}

impl Relay {
    fn new(next: Option<i32>, value: i32) -> Self {
        Self {
            base: super::behavior::BehaviorBase::new(-1),
            next,
            value,
        }
    }
}

impl super::behavior::Behavior<OneShip> for Relay {
    fn base(&self) -> &super::behavior::BehaviorBase {
        &self.base
    }

    fn base_mut(&mut self) -> &mut super::behavior::BehaviorBase {
        &mut self.base
    }

    fn bind(&mut self, _owner_id: Option<u32>) -> bool {
        true
    }

    fn poll(&mut self, _cx: &mut super::behavior::Cx<'_, OneShip>, _timer_c: f32) -> i32 {
        1
    }

    fn update(&mut self, cx: &mut super::behavior::Cx<'_, OneShip>) -> i32 {
        match self.next {
            Some(n) => cx.with_peer(n, |b, cx| b.update(cx)).unwrap_or(-1),
            None => self.value,
        }
    }
}

/// A peer called through `Cx::with_peer` reaches the manager's other
/// behaviours in turn, as the follower's dock delegate drives the goto
/// behaviour; the table is whole again afterwards.
#[test]
fn a_peer_reaches_the_other_peers() {
    let mut world = OneShip::new();
    let mut state = super::manager::ManagerState::new(false);
    let mut peers: Vec<Box<dyn super::behavior::Behavior<OneShip>>> = vec![
        Box::new(Relay::new(Some(1), 0)),
        Box::new(Relay::new(Some(2), 0)),
        Box::new(Relay::new(None, 7)),
    ];
    let mut cx = super::behavior::Cx::new(&mut world, 7, &mut state);
    cx.peers = Some(&mut peers);
    assert_eq!(cx.with_peer(0, |b, cx| b.update(cx)), Some(7));
    // An index outside the table is none.
    assert_eq!(cx.with_peer(9, |b, cx| b.update(cx)), None);
    assert_eq!(cx.with_peer(2, |b, cx| b.update(cx)), Some(7));
}

/// `RequestRelease` is `slot_60(1, &own id, -1)`: a request cancel that the
/// world hands the server (its `FormationLeave`), not an unnamed slot the
/// world refuses (o1c's formation trace, 2026-12-16).
#[test]
fn request_release_cancels_the_formation_request_with_the_own_id() {
    let mut world = OneShip::new();
    let mut formation = super::gun_convergence::FormationState::default();
    assert_eq!(formation.request_release(&mut world, 7), 0);
    assert_eq!(
        world.commands,
        vec![AiCommand::CancelRequest {
            kind: 1,
            target: 7,
            arg: -1,
        }]
    );
}

/// PT81: with the camera level, the screen's steering is turned into the
/// ship's axes through the frame of its forward axis and the camera's up:
/// unchanged for an unrolled ship, a quarter turn for a ship rolled a
/// quarter turn; the camera's up becomes the ship's up hint.
#[test]
fn the_level_camera_turns_the_steering_into_the_ships_axes() {
    let mut world = OneShip::new();
    let mut m = manager(&mut world);
    m.state.camera_level_status = 1;
    m.state.level_camera = true;
    m.state.camera_up = Vector::new(0.0, 1.0, 0.0);
    m.state.ship_up = Vector::new(1.0, 0.0, 0.0);
    let dir = Vector::new(-0.3, 0.2, 0.5);
    let steer = m.level_camera_steer(&mut world, 7, dir, false);
    assert_eq!(steer, dir);
    assert_eq!(m.state.ship_up, Vector::new(0.0, 1.0, 0.0));

    world.ship.orientation = Matrix {
        m: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    };
    let steer = m.level_camera_steer(&mut world, 7, dir, false);
    assert_eq!(steer, Vector::new(-0.2, -0.3, 0.5));
}

/// `get_docking_port` answers only with the dock behaviour current, its
/// flag up and the status 1: the watched object (none here) and the port
/// index of the dock behaviour.
#[test]
fn the_docking_port_answers_only_for_the_dock_behaviour_with_status_one() {
    let mut world = OneShip::new();
    let mut m = manager(&mut world);
    m.state.docking_port_flag = true;
    m.state.docking_port_status = 1;
    m.state.behavior = ids::GOTO;
    assert_eq!(m.docking_port(), None, "not the dock behaviour");
    m.state.behavior = ids::DOCK;
    assert_eq!(m.docking_port(), Some((None, 0)));
    m.state.docking_port_status = 2;
    assert_eq!(m.docking_port(), None, "a lane ring's status");
    m.state.docking_port_status = 1;
    m.state.docking_port_flag = false;
    assert_eq!(m.docking_port(), None, "the flag down");
}

/// The player's docking probe in formation on a server's client: the
/// leader's own target while the behaviour its server last reported is the
/// dock's (`common_behaviormanager.cpp:1732-1739`), within 1000 of the
/// player (PT253).
#[test]
fn a_docking_leader_shows_its_dock_on_a_servers_client() {
    use crate::data::archetype::eq_obj::Ship;
    use crate::data::config::GameData;
    use crate::object::World;
    use crate::object::world::{ShipSpawn, WorldConfig};
    for single_player in [false, true] {
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let config = WorldConfig {
            single_player,
            server_physics: false,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        world.load_system(7);
        let mut spawn = |id: u32, x: f32| {
            let at = ShipSpawn {
                id: Some(id),
                ..ShipSpawn::new(0x1234, 0, Vector::new(x, 0.0, 0.0), Matrix::IDENTITY)
            };
            world.spawn_ship(7, &at).expect("a ship")
        };
        let (me, leader) = (spawn(1, 0.0), spawn(2, 50.0));
        let (dock, far) = (spawn(3, 900.0), spawn(4, 1100.0));
        let mut status = |behavior: i32, target| {
            let o = world.get_mut(leader).unwrap();
            o.as_equipped_mut().unwrap().behavior_index = behavior;
            o.as_ship_mut().unwrap().target = target;
            world
                .with_behavior_manager(me, |m, world| {
                    m.state.behavior = ids::FORMATION;
                    m.state.sys.formation.formation_leader = Some(2);
                    m.player_docking_probe(world, me, 1);
                    m.state.docking_port_status
                })
                .expect("a manager")
        };
        // Single player asks the leader's own manager: none here.
        let shown = i32::from(!single_player);
        assert_eq!(status(ids::DOCK, Some(dock)), shown);
        assert_eq!(status(ids::DOCK, Some(far)), 0, "too far");
        assert_eq!(status(ids::DOCK, None), 0);
        assert_eq!(status(ids::GOTO, Some(dock)), 0, "not docking");
    }
}
