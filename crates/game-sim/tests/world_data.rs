//! The object model on the original game data (`outdir/`, decision O15):
//! a fighter with its loadout in he01, flown, turned, fired, rammed.
//! Behaviour checks against the C++ flight model's shape, not oracle
//! comparisons (those are `scenario_replay.rs` and `controller_replay.rs`).

mod support;

use game_sim::equip::{EquipKind, types};
use game_sim::object::world::{ShipSpawn, SolarSpawn, WorldConfig, WorldEvent};
use game_sim::object::{Command, ObjHandle, ObjectKind, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Quaternion, Transform, Vector};
use neuron_core::physics::StepMode;

fn speed(v: Vector) -> f64 {
    let (x, y, z) = (f64::from(v.x), f64::from(v.y), f64::from(v.z));
    (x * x + y * y + z * z).sqrt()
}

fn fighter(
    world: &mut game_sim::object::World,
    system: u32,
    at: Vector,
) -> game_sim::object::ObjHandle {
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        at,
        Matrix::IDENTITY,
    );
    world.spawn_ship(system, &spawn).expect("he_fighter spawns")
}

#[test]
fn a_ship_counts_the_ships_that_target_it() {
    // PT75: `CShip::set_target` tells the old and new target ships
    // (`notify_set_target`), and `get_targeted_enemy_count` counts the
    // live targeters; the target manager weighs it against a mission's
    // player enemy clamp.
    use game_sim::ai::world::AiWorld;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no ships");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let a = fighter(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let b = fighter(&mut world, system, Vector::new(500.0, 0.0, 0.0));
    let c = fighter(&mut world, system, Vector::new(-500.0, 0.0, 0.0));
    let d = fighter(&mut world, system, Vector::new(0.0, 500.0, 0.0));
    assert_eq!(world.targeted_enemy_count(a), 0);
    let _ = world.command(b, Command::SetTarget(Some(a), 0));
    let _ = world.command(c, Command::SetTarget(Some(a), 0));
    assert_eq!(world.targeted_enemy_count(a), 2);
    // The same target again changes nothing.
    let _ = world.command(b, Command::SetTarget(Some(a), 0));
    assert_eq!(world.targeted_enemy_count(a), 2);
    // A retarget moves the count.
    let _ = world.command(c, Command::SetTarget(Some(d), 0));
    assert_eq!(world.targeted_enemy_count(a), 1);
    assert_eq!(world.targeted_enemy_count(d), 1);
    let _ = world.command(b, Command::SetTarget(None, 0));
    assert_eq!(world.targeted_enemy_count(a), 0);
    // A jump drops the target; the sub-target's index stays (D1425).
    let _ = world.command(c, Command::SetTarget(Some(d), 3));
    world.drop_ship_target(c);
    let ship = world.get(c).and_then(|o| o.as_ship()).expect("a ship");
    assert_eq!((ship.target, ship.sub_target), (None, 3));
    assert_eq!(world.targeted_enemy_count(d), 0);
}

/// `Equipment::get_loot_appearance`: a commodity, a repair kit, a shield
/// battery and a projectile lie in space as their `loot_appearance`. y-e1:
/// a destroyed ship's counter-measure ammunition drops as its crate with
/// the crate's hit points, holding ten units with their own.
#[test]
fn dropped_ammunition_lies_in_its_crate() {
    use game_sim::data::equip_desc::EquipDesc;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to drop");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let (ammo, crate_id) = (
        create_id(b"ge_s_cm_01_ammo"),
        create_id(b"ge_s_cm_01_ammo_crate"),
    );
    let desc = EquipDesc {
        arch_id: ammo,
        count: 10,
        ..EquipDesc::new(world.strings())
    };
    let drops = world.loot_drops(ship, &[desc]);
    assert_eq!(drops.len(), 1);
    let drop = &drops[0];
    assert_eq!((drop.archetype, drop.contents), (crate_id, ammo));
    assert_eq!((drop.units, drop.hit_pts), (10, 250.0));
    assert_eq!(drop.contents_hit_pts, 2.0);

    // The others that have one, and one that has none.
    let db = &world.data().archetypes;
    let lies_as = |name: &[u8]| {
        db.loot_appearance(&db.equipment[&create_id(name)])
            .root
            .nickname
    };
    for (item, container) in [
        (&b"ge_s_repair_01"[..], &b"ge_s_repair_01_loot"[..]),
        (b"ge_s_battery_01", b"ge_s_battery_01_loot"),
        (b"li_gun01_mark01", b"li_gun01_mark01"),
    ] {
        assert_eq!(lies_as(item), create_id(container));
    }
}

#[test]
fn fighter_has_its_loadout_and_flies() {
    let Some(mut world) = support::world::world(WorldConfig {
        step_mode: StepMode::SinglePlayer,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: nothing to fly");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let o = world.get(ship).unwrap();
    assert_eq!(o.kind, ObjectKind::Ship);
    let eq = o.as_equipped().unwrap();
    assert!(eq.max_power > 0.0, "power plant fitted");
    assert_eq!(eq.power, eq.max_power);
    let engine = eq.equipment.first(types::ENGINE).expect("engine fitted");
    let EquipKind::Engine(state) = &engine.kind else {
        panic!("engine kind");
    };
    assert!(engine.is_active());
    assert!(state.controller_enabled);
    let guns = world.unguided_guns(ship);
    assert!(!guns.is_empty(), "guns fitted");
    println!(
        "nozzles {}, guns {}, items {}, groups {}",
        state.nozzles.len(),
        guns.len(),
        eq.equipment.len(),
        eq.arch_groups.len()
    );

    // Full throttle for three seconds: the speed rises toward the
    // terminal speed max_force / drag.
    world.command(ship, Command::SetThrottle(1.0));
    for _ in 0..90 {
        world.step(system, 1.0 / 30.0);
    }
    let i = world.inspect(ship).unwrap();
    let v = speed(i.velocity);
    println!(
        "speed after 3 s at full throttle: {v:.3} m/s, position {:?}",
        i.position
    );
    assert!(v > 10.0, "the engine pushes ({v})");
    // The ship faces -Z.
    assert!(i.velocity.z < 0.0);

    // Yaw for a second: the forward axis turns.
    world.command(ship, Command::SetAxisThrottle(Vector::new(0.0, 0.5, 0.0)));
    for _ in 0..30 {
        world.step(system, 1.0 / 30.0);
    }
    let turned = world.inspect(ship).unwrap();
    println!(
        "angular velocity after 1 s of yaw: {:?}",
        turned.angular_velocity
    );
    assert!(turned.orientation != i.orientation);
    assert!(turned.angular_velocity.y.abs() > 1e-3);
}

#[test]
fn guns_fire_bullets_that_hit_a_target() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to fire");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let shooter = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let target = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25400.0));
    let guns = world.unguided_guns(shooter);
    let mut fired = 0;
    let mut hits = 0;
    for tick in 1..=240u32 {
        if (10..=150).contains(&tick)
            && (tick - 10) % 5 == 0
            && let Some(aim) = world.inspect(target).map(|i| i.position)
        {
            world.command(
                shooter,
                Command::Fire {
                    guns: guns.clone(),
                    target: aim,
                },
            );
        }
        world.step(system, 1.0 / 30.0);
        for e in world.take_events() {
            match e {
                WorldEvent::Fired { .. } => fired += 1,
                WorldEvent::MunitionHit { .. } => hits += 1,
                _ => {}
            }
        }
    }
    let t = world.inspect(target).map(|i| (i.hit_pts, i.max_hit_pts));
    println!("bullets {fired}, hits {hits}, target {t:?}");
    assert!(fired > 0, "the guns fire");
    assert!(hits > 0, "the bullets hit");
    // Every bullet is gone once its lifetime ran out.
    assert!(
        world
            .objects_in(system)
            .iter()
            .all(|h| !world.is_projectile(*h))
    );
}

/// In single player the bullets are the client's (D651): the server's
/// tick leaves them alone, so the client's update alone ages them, once a
/// frame. Before, the server's tick aged them too, and the attackers' slow
/// torpedoes (15 s) died at 7.5 s, short of the station they were fired at
/// (the client-oracle's bp1, frames 1343 to 1376).
#[test]
fn the_single_player_server_leaves_the_bullets_to_the_client() {
    let config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let Some(mut world) = support::world::world(config) else {
        println!("outdir/ is missing: nothing to fire");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let bullet = world
        .create_bullet(
            system,
            &game_sim::object::world::ProjectileSpawn {
                archetype: create_id(b"veilborn_torpedo01_rtc_ammo"),
                owner: 77,
                position: Vector::new(15000.0, 3000.0, -25000.0),
                orientation: Matrix::IDENTITY,
                velocity: Vector::new(0.0, 0.0, -100.0),
                target: None,
                angular_velocity: Vector::ZERO,
            },
        )
        .expect("the bullet");
    let lifetime = |w: &game_sim::object::World| match w.get(bullet).map(|o| &o.data) {
        Some(game_sim::object::KindData::Beam(b)) => b.projectile.lifetime,
        _ => f32::NAN,
    };
    let before = lifetime(&world);
    for _ in 0..30 {
        world.step(system, 1.0 / 30.0);
    }
    assert_eq!(lifetime(&world), before, "the server's ticks do not age it");
}

#[test]
fn a_bullet_has_a_beam_arch_instance_that_follows_it() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to fire");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let spawn = game_sim::object::world::ProjectileSpawn {
        archetype: create_id(b"li_gun01_mark01_ammo"),
        owner: 0,
        position: Vector::new(10.0, 20.0, 30.0),
        orientation: Matrix::IDENTITY,
        velocity: Vector::new(0.0, 0.0, -750.0),
        target: None,
        angular_velocity: Vector::ZERO,
    };
    let bullet = world.create_bullet(system, &spawn).expect("a bullet");
    // li_gun01_mark01_ammo has no DA_archetype: the shared BEAM_ARCH node.
    let instance = world
        .get(bullet)
        .and_then(|o| o.engine.instance)
        .expect("an instance");
    assert_eq!(world.object_of_instance(instance), Some(bullet));
    let archetype = world
        .scene()
        .instance_archetype(instance)
        .expect("its archetype");
    assert_eq!(
        world.scene().archetype(archetype).map(|a| a.name.clone()),
        Some(b"BEAM_ARCH".to_vec())
    );
    let at = |w: &game_sim::object::World| w.scene().instance_transform(Some(instance)).translation;
    assert_eq!(at(&world), Vector::new(10.0, 20.0, 30.0));
    world.move_beams(system, 0.1);
    let moved = world.get(bullet).expect("bullet").engine.position;
    assert_eq!(at(&world), moved, "the beam pass moves the instance");
    assert!(moved.z < 30.0);
    world.destroy(bullet, 0);
    world.step(system, 1.0 / 30.0);
    assert!(world.object_of_instance(instance).is_none());
    assert!(
        world.scene().instance(instance).is_none(),
        "the instance went with it"
    );
}

/// PT302: six turrets (the Veilborn lair's and Dyson sphere's, a liner's)
/// shoot ammunition with a model; its bolt has the model's instance, and the
/// effect that shows it flies on that.
#[test]
fn a_bullet_with_a_model_has_its_instance() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to fire");
        return;
    };
    let system = create_id(b"ep02");
    world.load_system(system);
    let spawn = game_sim::object::world::ProjectileSpawn {
        archetype: create_id(b"lair_turret01_ammo"),
        owner: 0,
        position: Vector::new(10.0, 20.0, 30.0),
        orientation: Matrix::IDENTITY,
        velocity: Vector::new(0.0, 0.0, -1500.0),
        target: None,
        angular_velocity: Vector::ZERO,
    };
    let bullet = world.create_bullet(system, &spawn).expect("a bullet");
    let instance = world.get(bullet).and_then(|o| o.engine.instance);
    let instance = instance.expect("an instance");
    world.move_beams(system, 0.1);
    let moved = world.get(bullet).expect("bullet").engine.position;
    assert!(moved.z < 30.0);
    let shown = world.scene().instance_transform(Some(instance)).translation;
    assert_eq!(shown, moved);
    world.destroy(bullet, 0);
    world.step(system, 1.0 / 30.0);
    assert!(world.scene().instance(instance).is_none(), "gone with it");
}

#[test]
fn a_fighter_shatters_into_pieces_with_bodies() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to shatter");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let group = world.collision_group(ship);
    let pieces = world.collect_shatter_pieces(ship, 20);
    println!("{} pieces", pieces.len());
    assert!(!pieces.is_empty() && pieces.len() <= 20, "{}", pieces.len());
    for &p in &pieces {
        let o = world.get(p).expect("a piece");
        let instance = o.engine.instance.expect("on its instance");
        assert_eq!(world.object_of_instance(instance), Some(p));
        assert!(
            world.scene().instance_parent(Some(instance)).is_none(),
            "detached from the ship"
        );
        world.build_piece_sphere(p, &group);
    }
    let with_body = pieces.iter().filter(|&&p| world.body(p).is_some()).count();
    assert!(with_body > 0, "the pieces get bodies");
    let bodied: Vec<_> = pieces
        .iter()
        .copied()
        .filter(|&p| world.body(p).is_some())
        .collect();
    for p in bodied {
        world.add_to_velocity(p, Vector::new(0.0, 100.0, 0.0));
    }
    let before: Vec<Vector> = pieces
        .iter()
        .map(|&p| world.get(p).unwrap().engine.position)
        .collect();
    for _ in 0..10 {
        world.step(system, 1.0 / 30.0);
    }
    let moved = pieces
        .iter()
        .zip(&before)
        .filter(|&(&p, b)| {
            world.body(p).is_some() && world.get(p).unwrap().engine.position.y > b.y + 1.0
        })
        .count();
    assert!(moved > 0, "the world steps the pieces");
    // At most `max`: the rest is released.
    let other = fighter(&mut world, system, Vector::new(16000.0, 3000.0, -25000.0));
    assert_eq!(world.collect_shatter_pieces(other, 1).len(), 1);
}

/// `CollectChildPieces` asks for the first child again after each one
/// it collects, so a gun's turret, whose barrel it took first, is then
/// a leaf and collected too: a `dm_elite` with its turrets reaches
/// `explosion_dm_elite`'s `num_child_pieces` of 20, each turret after its
/// barrel.
#[test]
fn a_turret_is_collected_after_its_barrel() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to shatter");
        return;
    };
    let system = create_id(b"rh01");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"dm_elite"),
        create_id(b"rh_n_dm_elite_loadout01"),
        Vector::new(1000.0, 0.0, 1000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("dm_elite spawns");
    let pieces = world.collect_shatter_pieces(ship, 20);
    let names: Vec<Vec<u8>> = pieces
        .iter()
        .map(|&p| {
            let instance = world.get(p).and_then(|o| o.engine.instance);
            world
                .scene()
                .instance_name(instance)
                .0
                .unwrap_or_default()
                .to_vec()
        })
        .collect();
    assert_eq!(names.len(), 20, "the cap");
    let barrel = names
        .iter()
        .position(|n| n.as_slice() == b"li_smlturret_barrel_lod1")
        .expect("the barrel");
    assert_eq!(names[barrel + 1], b"li_smlturret_turret_lod1");
}

/// `CArchGroup::Destroy`'s `AttachDamageObjs(Owner, ParentDamageObjs())`
/// on the client's explosion of an equipped object
/// (`FClientEquippedObj::Slot1b0`): every separable group destroyed
/// attaches its `dmg_obj` caps at their `dmg_hp`, each an object of its
/// own, so the shatter after it collects them whole after the hull's parts.
/// o1's `dm_elite` escorts (`MSN01a_Donau_Escort`) shatter into 11 pieces
/// in the C++ client: the hull's 8 and its three caps.
#[test]
fn an_exploded_ships_damage_caps_shatter_with_its_hull() {
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: nothing to shatter");
        return;
    };
    let system = create_id(b"rh01");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"dm_elite"),
        create_id(b"MSN01a_Donau_Escort"),
        Vector::new(1000.0, 0.0, 1000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("dm_elite spawns");
    let _ = world.client_explode_equipped(ship);
    let pieces = world.collect_shatter_pieces(ship, 20);
    let archetypes: Vec<u32> = pieces
        .iter()
        .map(|&p| world.get(p).map_or(0, |o| o.archetype))
        .collect();
    assert_eq!(pieces.len(), 11, "{archetypes:?}");
    let hull = create_id(b"dm_elite");
    assert!(
        archetypes[..8].iter().all(|&a| a == hull),
        "the hull's parts first"
    );
    // In the C++ client's order (run 48040545443's `shatter` records).
    assert_eq!(
        archetypes[8..],
        [
            create_id(b"dm_elite_dmg_port_wing_cap"),
            create_id(b"dm_elite_dmg_starboard_wing_cap"),
            create_id(b"dm_elite_dmg_tail_cap"),
        ],
        "then the three caps"
    );
    for &p in &pieces[8..] {
        assert!(world.physical_radius_r(p).0 > 0.0, "a cap has a radius");
    }
}

/// `~CObject`: the objects hanging off an object's instance tree go with
/// it. o1 f11989: 0x12 (a `dm_elite` that does not shatter) gets its
/// damage caps (`AttachDamageObjs`) merged into its body at its death, and
/// the C++ client's `ClientObjDb_Reap` frees the caps' bodies, then the
/// hull's (run 50283738760's `delbody` records). Without it the port kept
/// the caps as a body of their own for good.
#[test]
fn an_objects_damage_caps_go_with_it() {
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: nothing to destroy");
        return;
    };
    let system = create_id(b"rh01");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"dm_elite"),
        create_id(b"MSN01a_Donau_Escort"),
        Vector::new(1000.0, 0.0, 1000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("dm_elite spawns");
    let plain = |world: &game_sim::object::World| {
        world
            .objects_in(system)
            .into_iter()
            .filter(|&h| world.get(h).is_some_and(|o| o.kind == ObjectKind::Object))
            .collect::<Vec<_>>()
    };
    let before = plain(&world);
    let _ = world.client_explode_equipped(ship);
    let caps: Vec<_> = plain(&world)
        .into_iter()
        .filter(|h| !before.contains(h))
        .collect();
    assert_eq!(caps.len(), 3, "its three damage caps");
    assert!(caps.iter().all(|&c| world.body(c).is_some()), "with bodies");
    world.destroy(ship, 0);
    world.reap();
    assert!(world.get(ship).is_none());
    for c in caps {
        assert!(world.get(c).is_none(), "a cap goes with the hull");
    }
}

/// `PhySys_GetRadius` of a body welded into another object's core (control
/// mode 2, `PhySys::Attach`) is the body's own radius, not the shared
/// core's: a `dm_elite`'s damage caps measure their own size while merged
/// into the hull, so the shatter splits each off (`PhySys::Detach`) with
/// its own mass of 200 per unit of radius. o1 f11989: the C++ client's
/// caps are radius 2.4987, 1.5346 and 2.4682 (its `shatter` records) and
/// fly off 5-7 times faster than the port's did with the whole ship's
/// radius (10.9, mass 2183.6 each).
#[test]
fn a_welded_damage_cap_measures_and_splits_at_its_own_size() {
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: nothing to shatter");
        return;
    };
    let system = create_id(b"rh01");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"dm_elite"),
        create_id(b"MSN01a_Donau_Escort"),
        Vector::new(1000.0, 0.0, 1000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("dm_elite spawns");
    let plain = |world: &game_sim::object::World| {
        world
            .objects_in(system)
            .into_iter()
            .filter(|&h| world.get(h).is_some_and(|o| o.kind == ObjectKind::Object))
            .collect::<Vec<_>>()
    };
    let before = plain(&world);
    let _ = world.client_explode_equipped(ship);
    let caps: Vec<_> = plain(&world)
        .into_iter()
        .filter(|h| !before.contains(h))
        .collect();
    assert_eq!(caps.len(), 3, "its three damage caps");
    let (ship_radius, _) = world.physical_radius_r(ship);
    let radii: Vec<f32> = caps.iter().map(|&c| world.physical_radius_r(c).0).collect();
    for &r in &radii {
        assert!(
            r > 0.0 && r < ship_radius * 0.5,
            "a cap's own radius: {r} (ship {ship_radius})"
        );
    }
    let pieces = world.collect_shatter_pieces(ship, 20);
    for (&c, &r) in caps.iter().zip(&radii) {
        assert!(pieces.contains(&c), "the cap is a piece");
        let mass = world.mass(c);
        let want = (f64::from(r) * 200.0) as f32;
        assert!(
            (mass - want).abs() <= want * 1e-5,
            "mass {mass} against {want}"
        );
    }
    let mut sorted = radii.clone();
    sorted.sort_by(f32::total_cmp);
    let expect = [1.5346f32, 2.4682, 2.4987];
    for (got, want) in sorted.iter().zip(expect) {
        assert!(
            (got - want).abs() < 1e-3,
            "radius {got} against the C++'s {want}"
        );
    }
}

#[test]
fn a_simple_object_spawns_with_a_body() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to spawn");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let simple = create_id(b"simple_depot_debris04");
    let at = Vector::new(100.0, 200.0, 300.0);
    let h = world
        .create_simple_object(system, simple, at)
        .expect("an object");
    let o = world.get(h).expect("the object");
    assert_eq!(o.kind, ObjectKind::Object);
    assert_eq!(o.engine.position, at);
    assert!(world.body(h).is_some(), "its body");
    assert!(world.moment_of_inertia(h).is_some());
    world.set_collision_group(h, b"grp");
    assert_eq!(world.collision_group(h), b"grp".to_vec());
    assert!(
        world
            .create_simple_object(system, create_id(b"no_such"), at)
            .is_err()
    );
}

#[test]
fn destruction_is_deferred_and_handles_expire() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let id = world.get(ship).unwrap().simple.id;
    assert_eq!(world.find(id), Some(ship));
    world.destroy(ship, 0);
    // Still readable until the reap at the end of the tick.
    assert!(world.inspect(ship).is_some_and(|i| i.dead));
    world.step(system, 1.0 / 30.0);
    assert!(world.get(ship).is_none());
    assert!(world.find(id).is_none());
    assert!(
        world
            .take_events()
            .iter()
            .any(|e| matches!(e, WorldEvent::Destroyed { id: d, .. } if *d == id))
    );
    // A new object reuses the slot under a new generation.
    let again = fighter(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    assert_eq!(again.index(), ship.index());
    assert_ne!(again, ship);
}

#[test]
fn a_blast_damages_shield_then_hull() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let blast = game_sim::object::damage::Blast {
        position: Vector::new(0.0, 0.0, 20.0),
        radius: 60.0,
        hull_damage: 400.0,
        energy_damage: 0.0,
    };
    let before = world.inspect(ship).unwrap().hit_pts;
    world.explode(system, &blast, 0, None);
    let after_first = world.inspect(ship).unwrap().hit_pts;
    // The functioning shield takes the first blast whole.
    assert_eq!(after_first, before);
    for _ in 0..10 {
        world.explode(system, &blast, 0, None);
    }
    let after = world.inspect(ship).map_or(0.0, |i| i.hit_pts);
    println!("hull {before} -> {after_first} -> {after}");
    assert!(
        after < before,
        "the hull takes damage once the shield is down"
    );
}

/// An object without a physics body (`CObject::get_physical_radius_r`,
/// `common_cobject.cpp:540`) is as large as its instance tree, and an
/// explosion, which asks the physics, does not find it.
#[test]
fn an_object_without_a_body_has_its_models_sphere() {
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: nothing to measure");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let at = Vector::new(100.0, 200.0, 300.0);
    let ship = fighter(&mut world, system, at);
    let (with_body, _) = world.physical_radius_r(ship);
    let instance = world.get(ship).unwrap().engine.instance;
    let (radius, centre) = world.instance_extent(instance, 0);
    let before = world.inspect(ship).unwrap().hit_pts;
    if let Some(eq) = world.get_mut(ship).and_then(|o| o.equipped.as_deref_mut()) {
        for e in eq.equipment.iter_mut() {
            if let EquipKind::Shield(s) = &mut e.kind {
                s.online = false;
            }
        }
    }
    world.get_mut(ship).unwrap().physical.body = None;
    let (seen, place) = world.physical_radius_r(ship);
    assert_eq!(seen, radius);
    assert!(seen > with_body / 4.0, "{seen} beside {with_body}");
    let frame = Transform::new(Matrix::IDENTITY, at);
    assert_eq!(place, neuron_core::math::transform_xform(&frame, centre));
    let blast = game_sim::object::damage::Blast {
        position: at,
        radius: 60.0,
        hull_damage: 400.0,
        energy_damage: 0.0,
    };
    world.explode(system, &blast, 0, None);
    assert_eq!(world.inspect(ship).unwrap().hit_pts, before);
}

/// The first shield of an equipped object: its hit points.
fn shield_hp(world: &game_sim::object::World, h: game_sim::object::ObjHandle) -> f32 {
    let eq = world
        .get(h)
        .and_then(|o| o.as_equipped())
        .expect("equipped");
    eq.equipment
        .iter()
        .find_map(|e| match &e.kind {
            EquipKind::Shield(s) => Some(s.hit_pts),
            _ => None,
        })
        .expect("a shield")
}

#[test]
fn the_shield_generator_regenerates_the_shield() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    // `CEShieldGenerator::CEShieldGenerator` activates the generator.
    let eq = world.get(ship).and_then(|o| o.as_equipped()).unwrap();
    assert!(
        eq.equipment
            .iter()
            .any(|e| matches!(e.kind, EquipKind::ShieldGenerator(_)) && e.is_functioning(false))
    );
    let blast = game_sim::object::damage::Blast {
        position: Vector::new(0.0, 0.0, 20.0),
        radius: 60.0,
        hull_damage: 50.0,
        energy_damage: 0.0,
    };
    world.explode(system, &blast, 0, None);
    let hit = shield_hp(&world, ship);
    for _ in 0..31 {
        world.step(system, 1.0 / 30.0);
    }
    let later = shield_hp(&world, ship);
    println!("shield {hit} -> {later}");
    assert!(later > hit, "the damaged shield regenerates");
}

/// `CEShieldGenerator::Destroy` (PT99; o1d f4019, a burning ship's
/// generator): a destroyed generator leaves its shield (`RemGen`), which
/// has no capacity left, goes offline with its collisions and never comes
/// back. The generator is shot off (the shield down first, as only then a
/// shot reaches an item) or burnt off by a fuse (a list with the separated
/// fate), on the player's own ship and on an NPC's. On a multiplayer
/// server the damage list destroys the item itself; in single player the
/// client's damage slot does, after the server marked it.
#[test]
fn a_shield_goes_offline_with_its_last_generator() {
    for case in 0..8 {
        let (single_player, player, shot) = (case & 1 != 0, case & 2 != 0, case & 4 != 0);
        if !lose_the_generator(single_player, player, shot) {
            println!("outdir/ is missing: no shield");
            return;
        }
    }
}

/// One case of `a_shield_goes_offline_with_its_last_generator`; false
/// without the data.
fn lose_the_generator(single_player: bool, player: bool, shot: bool) -> bool {
    use game_sim::equip::{Attachment, Fate};
    use game_sim::object::damage::DamageList;
    let config = WorldConfig {
        single_player,
        ..WorldConfig::default()
    };
    let Some(mut world) = support::world::world(config) else {
        return false;
    };
    let name = format!("single player {single_player}, player {player}, shot {shot}");
    let system = create_id(b"he01");
    world.load_system(system);
    let at = Vector::new(15000.0, 3000.0, -25000.0);
    let ship = fighter(&mut world, system, at);
    if player {
        world.get_mut(ship).unwrap().simple.owner_player = 1;
    }
    let items = |world: &game_sim::object::World, generator: bool| -> Vec<u16> {
        let eq = world.get(ship).and_then(|o| o.as_equipped()).unwrap();
        eq.equipment
            .iter()
            .filter(|e| match e.kind {
                EquipKind::ShieldGenerator(_) => generator,
                EquipKind::Shield(_) => !generator,
                _ => false,
            })
            .map(|e| e.id)
            .collect()
    };
    let (generators, shields) = (items(&world, true), items(&world, false));
    let ([generator], [shield_item]) = (generators.as_slice(), shields.as_slice()) else {
        panic!("one of each: {generators:?} {shields:?}");
    };
    // Online, its capacity, its generators and whether it collides.
    let shield = |world: &game_sim::object::World| {
        let eq = world.get(ship).and_then(|o| o.as_equipped()).unwrap();
        let e = eq.equipment.by_id(*shield_item).unwrap();
        let collides = matches!(
            e.attached.as_ref().and_then(|a| a.attachment),
            Some(Attachment::NonPhysical {
                collisions: true,
                ..
            })
        );
        match &e.kind {
            EquipKind::Shield(s) => (s.online, s.max_hit_pts, s.generators.len(), collides),
            _ => unreachable!(),
        }
    };
    let destroyed = |world: &game_sim::object::World| {
        let eq = world.get(ship).and_then(|o| o.as_equipped()).unwrap();
        eq.equipment
            .by_id(*generator)
            .is_none_or(|e| e.is_destroyed())
    };
    let (online, capacity, linked, collides) = shield(&world);
    assert!(
        online && collides && capacity > 0.0 && linked == 1,
        "{name}"
    );

    let mut list = DamageList::default();
    if shot {
        let ammo = create_id(b"li_gun01_mark01_ammo");
        let mut hits = 0;
        while shield(&world).0 {
            world.munition_collision(ship, 0, ammo, *shield_item, at);
            hits += 1;
            assert!(hits < 1000, "{name}: the shield goes down");
        }
        while !destroyed(&world) {
            assert_eq!(shield(&world).1, capacity, "{name}: damaged only");
            world.munition_collision(ship, 0, ammo, *generator, at);
            hits += 1;
            assert!(hits < 1000, "{name}: the generator goes");
        }
        list.add_damage_entry(*generator, 0.0, Fate::Destroyed);
    } else {
        list.add_damage_entry(*generator, 0.0, Fate::Separated);
        world.apply_damage_list(ship, &list);
        assert!(destroyed(&world), "{name}");
    }
    if single_player {
        assert_eq!(shield(&world).2, 1, "{name}: the client has yet to hear");
        let _ = world.client_destroy_equipment(ship, &list);
    }
    assert_eq!(shield(&world), (false, 0.0, 0, false), "{name}");
    // Past every shield's rebuild time.
    for _ in 0..900 {
        world.step(system, 1.0 / 30.0);
    }
    assert_eq!(shield(&world), (false, 0.0, 0, false), "{name}: for good");
    true
}

/// PT118, `CAttachedEquip::Disconnect` on the client: an item destroyed
/// without coming off or staying on (`FATE` 3 to 5) is the owner's
/// `notify(6)`, with the item's instances as they stood; one that stays
/// (`FATE_STAY`) or comes off as debris is not.
#[test]
fn an_item_gone_in_place_names_its_parts() {
    use game_sim::equip::Fate;
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: no equipment");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let guns = world.unguided_guns(ship);
    assert!(guns.len() >= 3);
    for (gun, fate) in guns
        .into_iter()
        .zip([Fate::HealthProxy, Fate::Destroyed, Fate::Separated])
    {
        let root = world
            .get(ship)
            .and_then(|o| o.as_equipped())
            .and_then(|eq| eq.equipment.by_id(gun))
            .and_then(|e| e.attached.as_ref()?.attachment?.root_instance())
            .expect("the gun's root");
        let mut list = game_sim::object::damage::DamageList::default();
        list.add_damage_entry(gun, 0.0, fate);
        let (separations, in_place) = world.client_destroy_equipment(ship, &list);
        assert_eq!(separations.len(), usize::from(fate == Fate::Separated));
        if fate == Fate::HealthProxy {
            assert_eq!(in_place.len(), 1, "{fate:?}");
            assert_eq!(in_place[0].owner, ship);
            assert_eq!(in_place[0].instances[0].0, root);
        } else {
            assert!(in_place.is_empty(), "{fate:?}");
        }
    }
}

#[test]
fn scanner_lists_and_tractor_pulls() {
    use game_sim::equip::misc::TractorFailure;
    use game_sim::object::world::{EquipStatus, LootSpawn, equipment_val};
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no sensors");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let other = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25400.0));
    let far = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -45000.0));
    let loot = world
        .spawn_loot(
            system,
            &LootSpawn {
                archetype: create_id(b"ge_s_cm_01_ammo_crate"),
                contents: create_id(b"ge_s_cm_01_ammo"),
                units: 5,
                contents_hit_pts: 10.0,
                owner: 0,
                position: Vector::new(15000.0, 3000.0, -25060.0),
                velocity: Vector::ZERO,
                ..LootSpawn::default()
            },
        )
        .expect("loot spawns");
    for _ in 0..15 {
        world.step(system, 1.0 / 30.0);
    }
    let seen = world.scan_list(ship);
    println!("scan list: {} objects", seen.len());
    assert!(seen.contains(&other), "the near fighter is listed");
    assert!(!seen.contains(&ship), "never the owner");
    assert!(
        !seen.contains(&far),
        "the far fighter is out of radar range"
    );

    // Equipment status of a gun: active, powered, ready.
    let gun = world.unguided_guns(ship)[0];
    let status = world.equipment_status(ship, gun).expect("a gun");
    println!("gun status {status:?}");
    assert_eq!(status.flags & EquipStatus::ACTIVE, EquipStatus::ACTIVE);
    assert_eq!(
        status.equip_flags & (EquipStatus::POWER_OK | EquipStatus::REFIRE_READY),
        EquipStatus::POWER_OK | EquipStatus::REFIRE_READY
    );
    assert!(matches!(
        world.equipment_val(ship, gun, equipment_val::MUZZLE_VELOCITY, 0.0),
        Ok(game_sim::object::world::EquipmentVal::Float(v)) if v > 0.0
    ));
    assert_eq!(world.equipment_status(ship, 0x7777), Err(-2));

    // The tractor reaches for the loot, holds it and asks to consume it.
    let tractor = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| eq.equipment.first(types::TRACTOR))
        .map(|e| e.id)
        .expect("a tractor");
    assert_eq!(
        world.tractor_add_target(ship, tractor, loot),
        TractorFailure::Ok
    );
    assert_eq!(
        world.tractor_add_target(ship, tractor, far),
        TractorFailure::NoContents
    );
    world.take_events();
    let mut reached = None;
    let mut consumed = None;
    for tick in 1..=120u32 {
        world.step(system, 1.0 / 30.0);
        for ev in world.take_events() {
            if let WorldEvent::Equip { event, .. } = ev {
                match event {
                    game_sim::equip::EquipEvent::TractorReached(_) => {
                        reached = reached.or(Some(tick))
                    }
                    game_sim::equip::EquipEvent::TractorConsume(_) => {
                        consumed = consumed.or(Some(tick))
                    }
                    _ => {}
                }
            }
        }
    }
    println!("tractor reached at {reached:?}, consume at {consumed:?}");
    let (r, c) = (
        reached.expect("the tip reaches the loot"),
        consumed.expect("consumed"),
    );
    assert!(c > r + 25, "the tip holds the loot about a second");
}

/// PT117: at the centre of a zone with a physical effect the immersion is
/// 1, but a scanner loses only the zone's `interference` of its range: all
/// of it stays in a zone that only does damage (he04's radioactive area),
/// 0.3 of it in fc06's Reppu cloud, so ships in there still see each other.
#[test]
fn a_scanner_in_a_zone_loses_its_interference_only() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no zones");
        return;
    };
    for (system, zone, kept) in [
        (
            &b"he04"[..],
            &b"Zone_he04_East_Dallas_radioactive_area"[..],
            1.0,
        ),
        (b"fc06", b"Zone_fc06_Reppu_cloud", 1.0 - f64::from(0.7f32)),
    ] {
        let (system, zone) = (create_id(system), create_id(zone));
        world.load_system(system);
        let centre = world
            .data()
            .universe
            .system_zones(system)
            .find(|z| z.nickname == zone)
            .expect("the zone")
            .pos;
        let ahead = |z: f32| Vector::new(centre.x, centre.y, centre.z + z);
        let ship = fighter(&mut world, system, centre);
        let near = fighter(&mut world, system, ahead(1000.0));
        for _ in 0..15 {
            world.step(system, 1.0 / 30.0);
        }
        let o = world.get(ship).expect("the ship");
        assert_eq!(o.simple.zone, Some(zone));
        assert!(o.simple.zone_immersion > 0.99, "at the centre");
        let (id, range) = o
            .as_equipped()
            .and_then(|eq| eq.equipment.first(types::SCANNER))
            .and_then(|e| match &e.kind {
                EquipKind::Scanner(s) => Some((e.id, s.range)),
                _ => None,
            })
            .expect("a scanner");
        let reach = f64::from(world.radar_range(ship, id).expect("a range"));
        println!("range {range}, in the zone {reach}");
        assert!((reach / f64::from(range) - kept).abs() < 0.01);
        assert!(world.scan_list(ship).contains(&near), "the ship 1 km off");
        assert!(world.scan_list(near).contains(&ship), "and the other way");
    }
}

/// PT281: `CSolar::init` puts a solar into its zone, so a cloud's
/// interference hides it from a ship outside (`CEScanner::add_obj`), as it
/// hides a ship.
#[test]
fn a_cloud_hides_the_solars_in_it() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no clouds");
        return;
    };
    let system = create_id(b"fc06");
    world.load_system(system);
    let cloud = world
        .data()
        .universe
        .system_zones(system)
        .find(|z| z.nickname == create_id(b"Zone_fc06_Reppu_cloud"))
        .expect("the zone")
        .pos;
    let mut platform = |at: Vector, name: &[u8]| {
        let solar = SolarSpawn {
            archetype: create_id(b"wplatform"),
            nickname: create_id(name),
            position: at,
            orientation: Matrix::IDENTITY,
            ..SolarSpawn::default()
        };
        world.spawn_solar(system, &solar).expect("the platform")
    };
    // High above the cloud, and one in it, each 1.9 km below its ship (the
    // cloud is 15 km high).
    let above = Vector::new(cloud.x, cloud.y + 60000.0, cloud.z);
    let edge = Vector::new(cloud.x, cloud.y + 13500.0, cloud.z);
    let hidden = platform(edge, b"hidden");
    let open = platform(above, b"open");
    world.build_solar_partition(system);
    assert!(world.get(hidden).unwrap().simple.scanner_interference() > 0.3);
    assert_eq!(world.get(open).unwrap().simple.scanner_interference(), 0.0);
    let off = |at: Vector| Vector::new(at.x, at.y + 1900.0, at.z);
    let outside = fighter(&mut world, system, off(edge));
    let near = fighter(&mut world, system, off(above));
    for _ in 0..15 {
        world.step(system, 1.0 / 30.0);
    }
    assert_eq!(world.get(outside).unwrap().simple.zone, None);
    assert!(world.scan_list(near).contains(&open), "in the open");
    assert!(!world.scan_list(outside).contains(&hidden), "in the cloud");
}

/// PT283: `phantom_physics` (`PhyCollisionStateManager`): a ship flies
/// through a jump hole and a gas pocket, and a shot still hits the pocket.
#[test]
fn a_ship_flies_through_jump_holes_and_gas_pockets() {
    use game_sim::object::asteroid::AsteroidData;
    // A multiplayer server leaves the ships' contacts to their clients.
    let single = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let system = create_id(b"he01");
    let at = Vector::new(15000.0, 3000.0, -25000.0);
    let start = Vector::new(at.x, at.y, at.z + 400.0);
    let make = |world: &mut World, what: &[u8]| -> ObjHandle {
        if what == b"mine_oxygen" {
            let rock = AsteroidData::default();
            return world
                .spawn_asteroid(system, create_id(what), 77, at, Matrix::IDENTITY, rock)
                .expect("the gas pocket");
        }
        let solar = SolarSpawn {
            archetype: create_id(what),
            nickname: create_id(b"in_the_way"),
            position: at,
            orientation: Matrix::IDENTITY,
            ..SolarSpawn::default()
        };
        world.spawn_solar(system, &solar).expect("the solar")
    };
    // (what, whether a ship passes)
    for (what, passes) in [
        (&b"jumphole"[..], true),
        (b"mine_oxygen", true),
        (b"space_factory01", false),
    ] {
        let Some(mut world) = support::world::world(single) else {
            println!("outdir/ is missing: nothing in the way");
            return;
        };
        world.load_system(system);
        let thing = make(&mut world, what);
        // A line that meets it: the queries find it as a solid body.
        let key = thing.to_key();
        let (from, hit) = (0..60u8)
            .find_map(|i| {
                let from = Vector::new(
                    at.x + f32::from(i) * 5.0,
                    at.y + f32::from(i % 7) * 5.0,
                    at.z + 2000.0,
                );
                let to = Vector::new(from.x, from.y, at.z - 2000.0);
                let hits = world
                    .physics(system)
                    .unwrap()
                    .find_ray_collisions(from, to, 1);
                let first = *hits.first()?;
                (first.user_key == key).then_some((from, first.point))
            })
            .expect("a line through it");
        let mut spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            Vector::new(from.x, from.y, hit.z + 30.0),
            Matrix::IDENTITY,
        );
        spawn.velocity = Vector::new(0.0, 0.0, -200.0);
        let ship = world.spawn_ship(system, &spawn).expect("a ship");
        world.command(ship, Command::SetThrottle(1.0));
        let mut crashes = 0;
        for _ in 0..90 {
            world.step(system, 1.0 / 30.0);
            crashes += world
                .take_events()
                .iter()
                .filter(|e| matches!(e, WorldEvent::Collision { .. }))
                .count();
        }
        let z = world.inspect(ship).map(|i| i.position.z);
        println!(
            "{}: {crashes} crashes, from {} at {} to {z:?}",
            String::from_utf8_lossy(what),
            spawn.position.z,
            hit.z
        );
        assert_eq!(crashes == 0, passes);
    }

    let Some(mut world) = support::world::world(single) else {
        return;
    };
    world.load_system(system);
    let _ = make(&mut world, b"mine_oxygen");
    let shooter = fighter(&mut world, system, start);
    let guns = world.unguided_guns(shooter);
    let mut hits = 0;
    for tick in 0..90 {
        if tick % 10 == 5 {
            let guns = guns.clone();
            world.command(shooter, Command::Fire { guns, target: at });
        }
        world.step(system, 1.0 / 30.0);
        for e in world.take_events() {
            if matches!(e, WorldEvent::MunitionHit { target, .. } if target == 77) {
                hits += 1;
            }
        }
    }
    println!("{hits} hits on the pocket");
    assert!(hits > 0);
}

/// PT280: an engine switched off ends its cruise and loses the charge
/// (`CEEngine::Activate(false)` calls `EngageCruise(false, false)`).
#[test]
fn an_engine_switched_off_loses_its_cruise() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no cruise");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let engine = |w: &game_sim::object::World| {
        w.get(ship)
            .and_then(|o| o.as_equipped())
            .and_then(|eq| eq.equipment.first(types::ENGINE))
            .and_then(|e| match &e.kind {
                EquipKind::Engine(s) => Some((e.id, s.cruise_active, s.cruise_charge_elapsed)),
                _ => None,
            })
            .expect("an engine")
    };
    let cruise = Command::EngageCruise {
        engage: true,
        instant: false,
    };
    let run = |w: &mut game_sim::object::World, ticks: u32| {
        for _ in 0..ticks {
            w.step(system, 1.0 / 30.0);
        }
    };
    let id = engine(&world).0;
    world.command(ship, cruise.clone());
    run(&mut world, 60);
    let charge = engine(&world).2;
    assert!(charge > 0.0, "it charges");
    world.command(ship, Command::ActivateEquip(id, false));
    assert_eq!(engine(&world), (id, false, 0.0));
    world.command(ship, Command::ActivateEquip(id, true));
    world.command(ship, cruise);
    run(&mut world, 1);
    let (_, active, again) = engine(&world);
    assert!(active && again < charge / 10.0, "{again} after {charge}");
}

/// PT270: a multiplayer server has a player's ship in the zone where its
/// client last reported it (`CSimple::update_zones`), not where the dead
/// reckoning flies it on to between two reports: a client that falls silent
/// on the way to a zone is not in it. Without a report there is no zone.
#[test]
fn a_players_zone_is_the_one_its_client_reports() {
    let config = WorldConfig {
        server_physics: true,
        ..WorldConfig::default()
    };
    let Some(mut world) = support::world::world(config) else {
        println!("outdir/ is missing: no zones");
        return;
    };
    let system = create_id(b"he04");
    let zone = create_id(b"Zone_he04_East_Dallas_radioactive_area");
    world.load_system(system);
    let mut zones = world.data().universe.system_zones(system);
    let area = zones.find(|z| z.nickname == zone).expect("the zone");
    let (centre, radius) = (area.pos, area.radius());
    drop(zones);
    let ship = fighter(&mut world, system, centre);
    world.get_mut(ship).unwrap().simple.owner_player = 1;
    let still = Quaternion::IDENTITY;
    world.rc_begin(ship, centre, Vector::ZERO, still, Vector::ZERO);
    let step = |world: &mut World, frames: u32| {
        for _ in 0..frames {
            world.step(system, 1.0 / 30.0);
        }
        let o = world.get(ship).expect("the ship");
        (o.simple.zone, o.engine.position.z - centre.z)
    };
    assert_eq!(step(&mut world, 5).0, None, "no report yet");

    // Two reports on the way in, 1000 m apart in a second, the last 100 m
    // before the edge; then none for two seconds.
    let ahead = |z: f32| Vector::new(centre.x, centre.y, centre.z + radius + z);
    world.rc_set(ship, ahead(1100.0), still, 1.0);
    step(&mut world, 30);
    world.rc_set(ship, ahead(100.0), still, 2.0);
    let (at, z) = step(&mut world, 60);
    println!("the dead reckoning is {} m inside", radius - z);
    assert!(z < radius - 1000.0, "it flew on into the zone");
    assert_eq!(at, None, "the client was outside");

    world.rc_set(ship, ahead(-200.0), still, 4.0);
    assert_eq!(step(&mut world, 1).0, Some(zone), "and now inside");
    let o = world.get(ship).unwrap();
    assert!(o.simple.zone_immersion > 0.0);
}

#[test]
fn a_gate_opens_and_closes_and_a_bay_cycles() {
    use game_sim::object::KindData;
    use game_sim::object::anim::BayState;
    use game_sim::object::world::SolarSpawn;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no gates");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let gate = world
        .spawn_solar(
            system,
            &SolarSpawn {
                archetype: create_id(b"jumpgate"),
                loadout: 0,
                nickname: create_id(b"test_gate"),
                position: Vector::new(0.0, 0.0, 0.0),
                orientation: Matrix::IDENTITY,
                // A gate plays its open animation (`CSolar::init`'s
                // destination test).
                dest_system: create_id(b"he02"),
                ..SolarSpawn::default()
            },
        )
        .expect("the gate spawns");
    let duration = match &world.get(gate).unwrap().data {
        KindData::Solar(s) => s.gate_anim.map(|p| p.duration),
        _ => None,
    };
    println!("gate animation {duration:?} s");
    assert!(duration.is_some_and(|d| d > 0.0), "Sc_open dock is found");
    world.set_always_update(gate, true);
    assert_eq!(world.activate_gate(gate, true), Some(true));
    let mut codes = Vec::new();
    let dt = 1.0 / 30.0;
    for tick in 1..=800u32 {
        if tick == 400 {
            assert_eq!(world.activate_gate(gate, false), Some(true));
        }
        world.step(system, dt);
        for ev in world.take_events() {
            if let WorldEvent::Gate { code, .. } = ev {
                codes.push((tick, code));
            }
        }
    }
    println!("gate notifications {codes:?}");
    let order: Vec<i32> = codes.iter().map(|c| c.1).collect();
    assert_eq!(order, vec![0, 1, 2, 3]);
    // Open 10 s after it starts to open, closing 5 s after the request.
    assert!((300..=303).contains(&(codes[1].0 - codes[0].0)));
    assert!((150..=152).contains(&(codes[2].0 - 400)));
    // Closed once the reverse playback ran its 5.83 s.
    assert!((174..=177).contains(&(codes[3].0 - codes[2].0)));

    // A ship's bay: the doors take the bay animation's time each way.
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let bay =
        |w: &game_sim::object::World| w.get(ship).and_then(|o| o.as_ship()).map(|s| s.bay_state);
    let time = world.open_bay(ship);
    println!("bay doors need {time} s");
    assert_eq!(bay(&world), Some(BayState::Opening));
    let mut ticks = 0;
    while bay(&world) != Some(BayState::Open) && ticks < 600 {
        world.step(system, dt);
        ticks += 1;
    }
    println!("bay open after {ticks} ticks");
    assert_eq!(bay(&world), Some(BayState::Open));
    assert!((f64::from(ticks) * f64::from(dt) - time).abs() < 0.1);
    world.close_bay(ship);
    assert_eq!(bay(&world), Some(BayState::Closing));
    for _ in 0..=ticks + 2 {
        world.step(system, dt);
    }
    assert_eq!(bay(&world), Some(BayState::Closed));
}

/// PT282: a lost wing ends the bay doors' animation for good
/// (`CArchGroupManager::DestroyGroups`, `CShip::flush_animations`): the bay
/// is open at once, without the doors' notice, and the shield stays up.
#[test]
fn a_ship_without_a_wing_opens_its_bay_at_once() {
    use game_sim::equip::Fate;
    use game_sim::object::anim::BayState;
    use game_sim::object::damage::{DamageEntry, DamageList};
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no bay doors");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let at = Vector::new(15000.0, 3000.0, -25000.0);
    let whole = fighter(&mut world, system, at);
    let torn = fighter(&mut world, system, Vector::new(at.x, at.y + 500.0, at.z));
    let wing = world
        .get(torn)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| {
            eq.arch_groups
                .iter()
                .find(|g| g.name.ends_with(b"fin_lod1"))
        })
        .map(|g| g.id)
        .expect("a wing");
    let list = DamageList {
        entries: vec![DamageEntry {
            sub_obj_id: wing,
            hit_pts: 0.0,
            fate: Fate::Separated,
        }],
        ..DamageList::default()
    };
    world.apply_damage_list(torn, &list);
    world.take_events();
    let state = |w: &World, h: ObjHandle| {
        let o = w.get(h).unwrap();
        let shield = o.as_equipped().unwrap().equipment.first(types::SHIELD);
        (
            o.as_ship().unwrap().bay_state,
            shield.is_some_and(|e| e.active),
        )
    };
    assert!(world.open_bay(whole) > 0.0);
    assert_eq!(state(&world, whole), (BayState::Opening, false));
    assert_eq!(world.open_bay(torn), 0.0);
    assert_eq!(state(&world, torn), (BayState::Open, true));
    let doors: Vec<_> = world
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            WorldEvent::BayDoor { ship, .. } => Some(ship),
            _ => None,
        })
        .collect();
    assert_eq!(doors, [world.get(whole).unwrap().simple.id]);
    world.close_bay(torn);
    assert_eq!(state(&world, torn), (BayState::Closed, true));
}

#[test]
fn hardpoint_summary_and_explosion_sphere() {
    use game_sim::object::bounds::HardpointSummary;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no hardpoints");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(100.0, 200.0, 300.0));
    let root = world.get(ship).unwrap().engine.instance;
    let mut summary = HardpointSummary::default();
    let count = summary.analyze_instance(world.scene(), root);
    println!("{count} hardpoints");
    assert!(count > 10);
    assert!(summary.find_name(b"hpweapon01").is_some(), "case ignored");
    assert_eq!(summary.find_name_instance(b"HpWeapon01"), root);
    assert!(summary.info_by_name(b"NoSuchHardpoint").is_none());
    summary.expire_instance();
    assert_eq!(summary.find_name_instance(b"HpWeapon01"), None);
    let (_, ps) = world
        .find_hardpoint_ps(root, b"HpWeapon01")
        .expect("on the root");
    println!("HpWeapon01 at {:?}", ps.translation);

    let (radius, center) = world.explosion_dmg_bounding_sphere(ship).expect("a sphere");
    println!("explosion sphere {radius} at {center:?}");
    assert!(radius > 1.0 && radius < 100.0);
    let d = speed(Vector::new(
        center.x - 100.0,
        center.y - 200.0,
        center.z - 300.0,
    ));
    assert!(d < f64::from(radius), "the sphere holds the ship's origin");
}

/// A gun's turret joints, as the world holds them.
fn gun_joints(
    world: &game_sim::object::World,
    h: game_sim::object::ObjHandle,
    id: game_sim::equip::SubObjId,
) -> (
    game_sim::equip::turret::JointChannel,
    game_sim::equip::turret::JointChannel,
) {
    let e = world
        .get(h)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| eq.equipment.by_id(id))
        .expect("gun");
    match &e.kind {
        EquipKind::Gun(g) => (g.yaw, g.pitch),
        _ => panic!("not a gun"),
    }
}

#[test]
fn turrets_turn_onto_a_locked_target() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no turrets");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let shooter = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    // Ahead, a little up and to the right: within a gun's limits.
    let target = fighter(&mut world, system, Vector::new(15060.0, 3040.0, -25400.0));
    let guns = world.unguided_guns(shooter);
    let movable: Vec<_> = guns
        .iter()
        .copied()
        .filter(|&g| gun_joints(&world, shooter, g).0.is_bound())
        .collect();
    println!("guns {guns:?}, turret guns {movable:?}");
    assert!(!movable.is_empty(), "the fighter's guns turn on joints");
    let aim = world.inspect(target).unwrap().position;
    // The wing guns hang sideways: each pitches only outwards, so only the
    // guns on the target's side can point at it.
    let pointing: Vec<_> = movable
        .iter()
        .copied()
        .filter(|&g| world.gun_can_point_at(shooter, g, aim, 0.0))
        .collect();
    println!("guns that can point at the target {pointing:?}");
    assert!(!pointing.is_empty() && pointing.len() < movable.len());
    // Straight behind is outside every pitch window.
    let behind = Vector::new(15000.0, 3000.0, -24000.0);
    assert!(
        movable
            .iter()
            .all(|&g| !world.gun_can_point_at(shooter, g, behind, 0.0))
    );
    let movable = pointing;
    for &g in &movable {
        let (yaw, pitch) = gun_joints(&world, shooter, g);
        println!(
            "gun {g}: yaw limited {} pitch bound {}, origin {:?}",
            yaw.limited,
            pitch.is_bound(),
            world.turret_origin(shooter, g)
        );
        assert!(world.gun_set_target(shooter, g, Some(target), 0));
        assert!(!world.gun_set_target(shooter, g, Some(target), 0));
    }
    // The aim is set and the joints wait for the animation update.
    let (yaw, pitch) = gun_joints(&world, shooter, movable[0]);
    println!("aim yaw {} pitch {}", yaw.desired, pitch.desired);
    assert!(yaw.desired != 0.0 || pitch.desired != 0.0);
    assert!(!world.pending_joints().is_empty());
    for _ in 0..90 {
        world.step(system, 1.0 / 30.0);
    }
    for &g in &movable {
        let (yaw, pitch) = gun_joints(&world, shooter, g);
        println!(
            "gun {g}: yaw {} -> {}, pitch {} -> {}, settled {} {}",
            yaw.current, yaw.desired, pitch.current, pitch.desired, yaw.settled, pitch.settled
        );
        assert!(
            yaw.within(0.01) && pitch.within(0.01),
            "the joints reached the aim"
        );
        assert!(world.gun_can_see_target(shooter, g, 0.05));
    }
    // A target point overrides the lock for two seconds.
    let g = movable[0];
    world.gun_set_target_point(shooter, g, Vector::new(14940.0, 3000.0, -25400.0));
    world.step(system, 1.0 / 30.0);
    let (yaw, _) = gun_joints(&world, shooter, g);
    println!("target point yaw {}", yaw.desired);
    assert!(yaw.desired != gun_joints(&world, shooter, movable[0]).0.current || yaw.settled);
}

#[test]
fn an_ai_fighter_gets_a_manager_and_idles() {
    use game_sim::ai::behavior::{DirectiveOp, ids};
    use game_sim::ai::state_graph::GraphType;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to fly");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    world.command(ship, Command::SetThrottle(1.0));
    let graph = world
        .data()
        .state_graphs
        .find(b"FIGHTER", GraphType::Leader);
    assert!(graph >= 0, "FIGHTER graph");
    assert_eq!(world.submit_state(ship, graph, None), 0);
    let manager = world.behavior_manager(ship).expect("a manager");
    assert_eq!(manager.state.state_graph_id(), graph);
    assert_eq!(manager.state.behavior, ids::IDLE);
    let eq = world.get(ship).and_then(|o| o.as_equipped()).unwrap();
    assert!(eq.has_behavior);
    assert_eq!(eq.behavior_index, ids::IDLE);
    for _ in 0..30 {
        world.step(system, 1.0 / 30.0);
    }
    // The idle behaviour stops the ship.
    let i = world.inspect(ship).unwrap();
    assert_eq!(i.ship.map(|s| s.throttle), Some(0.0));
    // A delay directive runs and ends.
    assert_eq!(world.submit_directive(ship, &DirectiveOp::Delay(0.5)), 1);
    assert_eq!(
        world.behavior_manager(ship).unwrap().state.behavior,
        ids::DELAY
    );
    for _ in 0..30 {
        world.step(system, 1.0 / 30.0);
    }
    let state = &world.behavior_manager(ship).unwrap().state;
    assert_eq!(state.directive[0], 0);
    assert!(state.completed.contains(&(ids::DELAY, 0)));
}

#[test]
fn the_ship_leads_its_target_over_its_gun_statistics() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no gun statistics");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let shooter = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let target = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25400.0));
    // Three guns without a seeker; the missile launcher, off until the AI
    // switches it on, is not counted.
    let stats = world.ship_gun_stats(shooter).expect("a ship");
    println!("gun stats {stats:?}");
    assert_eq!(stats.active_guns, 3);
    assert_eq!(stats.cm_droppers, 0);
    assert!(stats.avg_muzzle_velocity > 0.0 && stats.max_munition_range > 400.0);
    // Switching it on dirties the cache; it counts as a dropper then.
    let unguided = world.unguided_guns(shooter);
    let launcher = game_sim::ai::world::AiWorld::find_equipment(&world, shooter, types::GUN)
        .unwrap_or_default()
        .into_iter()
        .find(|id| !unguided.contains(id))
        .expect("the missile launcher");
    world.command(shooter, Command::ActivateEquip(launcher, true));
    assert_eq!(
        world.ship_gun_stats(shooter).map(|s| s.cm_droppers),
        Some(1)
    );
    assert_eq!(world.ship_lead_fire_position(shooter), None, "no target");
    world.command(shooter, Command::SetTarget(Some(target), 0));
    // Both at rest: the lead is the target's centre of mass, 400 m away.
    let lead = world.ship_lead_fire_position(shooter).expect("in range");
    assert!((f64::from(lead.z) + 25400.0).abs() < 10.0, "{lead:?}");
}

#[test]
fn the_ai_reads_loot_and_the_hold_and_points_the_tractor() {
    use game_sim::ai::behavior::ids;
    use game_sim::ai::loot::LootBehavior;
    use game_sim::ai::world::{AiCommand, AiWorld};
    use game_sim::object::world::LootSpawn;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no loot");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let loot = world
        .spawn_loot(
            system,
            &LootSpawn {
                archetype: create_id(b"ge_s_cm_01_ammo_crate"),
                contents: create_id(b"ge_s_cm_01_ammo"),
                units: 5,
                contents_hit_pts: 10.0,
                owner: 0,
                position: Vector::new(15000.0, 3000.0, -25060.0),
                velocity: Vector::ZERO,
                ..LootSpawn::default()
            },
        )
        .expect("loot spawns");
    let view = AiWorld::loot(&world, loot).expect("a container");
    println!("loot {view:?}");
    assert_eq!(view.units, 5);
    assert!(view.can_ai_tractor);
    // The contents are a countermeasure.
    assert_eq!(view.contents_class, 0x21);
    assert!(AiWorld::loot(&world, ship).is_none());
    let (remaining, hold) = AiWorld::cargo_hold(&world, ship).expect("a ship's hold");
    println!("hold {remaining} of {hold}");
    assert!(hold > 0.0 && remaining >= 0.0 && remaining <= f64::from(hold));
    assert!(AiWorld::cargo_hold(&world, loot).is_none());

    // The manager's loot behaviour takes the tractor's reach, the system
    // manager its id; the tractor command takes the loot.
    assert!(world.ensure_behavior_manager(ship));
    let m = world.behavior_manager(ship).expect("a manager");
    let tractor = m.state.sys.tractor.equip_id;
    assert_ne!(tractor, 0);
    let b = m
        .behavior(ids::LOOT)
        .and_then(|b| b.as_any())
        .and_then(|a| a.downcast_ref::<LootBehavior>())
        .expect("the loot behaviour");
    assert_eq!(b.has_tractor, 1);
    let reach = b.tractor_reach;
    let range = AiWorld::equipment(&world, ship, tractor)
        .and_then(|i| i.range)
        .expect("a range");
    assert_eq!(reach, (f64::from(range) * 0.75) as f32);
    let tractor_at = |equipment| AiCommand::Tractor {
        equipment,
        target: loot,
    };
    assert_eq!(AiWorld::command(&mut world, ship, tractor_at(tractor)), 0);
    assert_eq!(AiWorld::command(&mut world, ship, tractor_at(0x7777)), -2);
}

/// The live field rocks of a system.
fn rocks(world: &game_sim::object::World, system: u32) -> Vec<game_sim::object::ObjHandle> {
    world
        .objects_in(system)
        .into_iter()
        .filter(|h| {
            world
                .get(*h)
                .is_some_and(|o| o.kind == ObjectKind::Asteroid && !o.dead)
        })
        .collect()
}

#[test]
fn a_fields_empty_cube_frequency_leaves_cubes_without_rocks() {
    // PT57: the server's load truncates `empty_cube_frequency` to an integer
    // (`FSrvAsteroidField::load`), so its fields fill every cube; in single
    // player the walked field is the client's, whose float frequency
    // (`CliAsteroidCreateAndLoad`'s `set_empty_freq`) the world takes
    // through `set_asteroid_field_fill` and leaves some cubes empty.
    let placed_ids = |freq: Option<f32>| {
        let mut world = support::world::world(WorldConfig::default())?;
        let system = create_id(b"ve03");
        world.load_asteroid_fields(system);
        if let Some(freq) = freq {
            for (zone, fill, _) in world.asteroid_field_fills(system) {
                assert!(world.set_asteroid_field_fill(system, zone, fill, freq));
                assert!(
                    world
                        .asteroid_field_fills(system)
                        .iter()
                        .any(|&(z, f, e)| z == zone && f == fill && e == freq)
                );
            }
        }
        let _ship = fighter(&mut world, system, Vector::new(53637.0, 0.0, -25391.0));
        world.step(system, 1.0 / 30.0);
        let mut ids: Vec<u32> = rocks(&world, system)
            .into_iter()
            .filter_map(|h| world.get(h).map(|o| o.simple.id))
            .collect();
        ids.sort_unstable();
        Some(ids)
    };
    let Some(server) = placed_ids(None) else {
        println!("outdir/ is missing: no asteroid fields");
        return;
    };
    let client = placed_ids(Some(0.6)).expect("the same world");
    println!(
        "server's frequency: {} rocks, 0.6: {}",
        server.len(),
        client.len()
    );
    assert!(client.len() < server.len(), "some cubes are left empty");
    assert!(client.iter().all(|id| server.binary_search(id).is_ok()));
}

#[test]
fn an_asteroid_field_fills_around_a_ship_and_empties_behind_it() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no asteroid fields");
        return;
    };
    let system = create_id(b"ve03");
    let count = world.load_asteroid_fields(system);
    println!("ve03: {count} asteroid fields");
    assert_eq!(count, 5, "the five [Asteroids] sections of br03.ini");
    // `ram_asteroid`'s start, in the Keswick ice field.
    let pos = Vector::new(53637.0, 0.0, -25391.0);
    let zone_of = |w: &game_sim::object::World, i: usize| {
        let f = &w.asteroid_fields(system)[i];
        f.field
            .zone
            .and_then(|z| w.data().universe.zones.get(&z))
            .cloned()
    };
    let near: Vec<usize> = (0..count)
        .filter(|&i| world.asteroid_fields(system)[i].near_field(zone_of(&world, i).as_ref(), pos))
        .collect();
    println!("fields near the ship: {near:?}");
    assert!(!near.is_empty(), "the ship is in a field");
    assert!(rocks(&world, system).is_empty());
    let ship = fighter(&mut world, system, pos);
    world.step(system, 1.0 / 30.0);
    let cubes: usize = near
        .iter()
        .map(|&i| world.asteroid_fields(system)[i].cubes.len())
        .sum();
    let placed = rocks(&world, system);
    println!("after one step: {cubes} cubes, {} rocks", placed.len());
    assert!(cubes > 0 && cubes <= 9 * near.len());
    assert!(!placed.is_empty(), "the filled cubes place rocks");
    // Every rock is the shared object of its cube, fixed and listed.
    for &h in &placed {
        let o = world.get(h).expect("a rock");
        let game_sim::object::KindData::Asteroid(a) = &o.data else {
            panic!("an asteroid");
        };
        assert!(a.listed && !a.mine);
        assert!(world.body(h).is_some());
        assert_eq!(world.find(o.simple.id), Some(h));
    }
    // The cubes stay while the ship is there.
    for _ in 0..60 {
        world.step(system, 1.0 / 30.0);
    }
    assert_eq!(rocks(&world, system).len(), placed.len());
    // Without an observer they count 3 s, go far, and go at the next walk.
    world.destroy(ship, 0);
    let mut gone_at = None;
    for tick in 1..=200u32 {
        world.step(system, 1.0 / 30.0);
        if gone_at.is_none() && rocks(&world, system).is_empty() {
            gone_at = Some(tick);
        }
    }
    println!("the rocks went after {gone_at:?} steps");
    let gone_at = gone_at.expect("the rocks are dropped");
    assert!((90..=93).contains(&gone_at), "3 s, then a walk");
    assert!(
        near.iter()
            .all(|&i| world.asteroid_fields(system)[i].cubes.is_empty())
    );
}

/// A system unloaded while rocks are off the server's list, in the step
/// between their cube's going far and its end, takes them with it (PT242).
#[test]
fn an_unload_takes_the_rocks_of_the_cubes_that_went_far() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no asteroid fields");
        return;
    };
    let system = create_id(b"ve03");
    world.load_asteroid_fields(system);
    let ship = fighter(&mut world, system, Vector::new(53637.0, 0.0, -25391.0));
    world.step(system, 1.0 / 30.0);
    world.destroy(ship, 0);
    // The rocks on the list, and those the cubes hold.
    let listed = |w: &game_sim::object::World| {
        let fields = w.asteroid_fields(system).iter();
        let held = fields
            .flat_map(|f| f.cubes.values())
            .flat_map(|c| &c.objects);
        (rocks(w, system).len(), held.count())
    };
    let mut steps = 0;
    while listed(&world).0 > 0 {
        world.step(system, 1.0 / 30.0);
        steps += 1;
        assert!(steps < 200, "the cubes go far");
    }
    let (_, there) = listed(&world);
    println!("{there} rocks off the list after {steps} steps");
    assert!(there > 0, "their cubes end at the next walk");
    world.unload_system(system);
    assert_eq!(world.census(), (0, 0));
}

/// A station whose behaviour ticks (one that holds a dock request) gives its
/// thrust commands as a ship does. In the reference they end in `GameObject`'s
/// bodies (`server_gameobject.cpp:913-916`, `:931-939`): each of the slots that
/// only `Ship` has answers -3 and changes nothing. `behavior_replay` leaves
/// these commands out of its comparison, as the oracle does not record them.
#[test]
fn a_station_refuses_a_ships_commands() {
    use game_sim::ai::world::{AiCommand, AiWorld, StrafeDir};
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no station");
        return;
    };
    let system = create_id(b"he01");
    let station = create_id(b"he01_11");
    let made = world.load_system_solars_where(system, |s| s.nickname == station);
    let h = *made.first().expect("he01_11 spawns");
    let up = Vector::new(0.0, 1.0, 0.0);
    let commands = [
        AiCommand::SetThrottle(1.0),
        AiCommand::SetAxisThrottle(up),
        AiCommand::SetNudge(up),
        AiCommand::SetStrafe(StrafeDir::from_value(1)),
        AiCommand::SetTarget {
            target: Some(h),
            subtarget: 1,
        },
        AiCommand::EngageCruise {
            engage: true,
            instant: true,
        },
        AiCommand::SetThrustersActive(true),
        AiCommand::Request {
            kind: 0,
            target: station,
            second: 0,
            flag: 0,
        },
        AiCommand::CancelRequest {
            kind: 0,
            target: station,
            arg: 0,
        },
        AiCommand::GoTradeLane {
            entrance: Some(h),
            exit: Some(h),
            fast_exit: false,
            speed: 1.0,
        },
        AiCommand::StopTradeLane,
    ];
    let state = |w: &game_sim::object::World| format!("{:?}", w.get(h));
    let before = state(&world);
    for command in commands {
        let name = format!("{command:?}");
        assert_eq!(AiWorld::command(&mut world, h, command), -3, "{name}");
        assert_eq!(state(&world), before, "{name} changed the station");
    }
    assert!(world.take_server_requests().is_empty());
}

#[test]
fn a_docking_point_opens_and_closes() {
    use game_sim::object::world::ActivateResult;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no docking points");
        return;
    };
    let system = create_id(b"he01");
    let station = create_id(b"he01_11");
    let made = world.load_system_solars_where(system, |s| s.nickname == station);
    let h = *made.first().expect("he01_11 spawns");
    let points: Vec<(Vec<u8>, Option<f32>)> = world
        .get(h)
        .and_then(|o| o.as_equipped())
        .map(|eq| {
            eq.docking_points
                .iter()
                .map(|p| (p.anim.clone(), p.playback.map(|b| b.duration)))
                .collect()
        })
        .unwrap_or_default();
    println!("docking points {points:?}");
    let index = points
        .iter()
        .position(|p| p.1.is_some_and(|d| d > 0.0))
        .expect("a docking point with an animation");
    let duration = points[index].1.unwrap_or(0.0);
    assert_eq!(
        world.activate_docking_point(h, true, index),
        ActivateResult::Changed
    );
    assert_eq!(
        world.activate_docking_point(h, true, index),
        ActivateResult::NoChange
    );
    assert_eq!(
        world.activate_docking_point(h, true, 99),
        ActivateResult::Failed
    );
    let (states, any) = world.docking_activate_state(h);
    assert!(any && states[index]);
    // A solar far from players updates only while kept updated.
    world.step(system, 1.0 / 30.0);
    assert!(
        world
            .take_events()
            .iter()
            .all(|e| !matches!(e, WorldEvent::DockAnim { .. }))
    );
    world.set_always_update(h, true);
    let time = |w: &game_sim::object::World| {
        w.get(h)
            .and_then(|o| o.as_equipped())
            .and_then(|eq| eq.docking_points[index].playback)
            .map_or(-1.0, |p| p.time)
    };
    let dt = 1.0 / 30.0;
    let mut events = Vec::new();
    let mut open_at = None;
    for tick in 1..=600u32 {
        if tick == 300 {
            assert_eq!(
                world.activate_docking_point(h, false, index),
                ActivateResult::Changed
            );
        }
        world.step(system, dt);
        for ev in world.take_events() {
            if let WorldEvent::DockAnim { index: i, open, .. } = ev {
                events.push((tick, i, open));
            }
        }
        if open_at.is_none() && time(&world) >= duration {
            open_at = Some(tick);
        }
    }
    println!("dock animation {duration} s: events {events:?}, open at {open_at:?}");
    assert_eq!(events.first(), Some(&(1, index, true)));
    let open_at = open_at.expect("the point opens");
    let expected = (f64::from(duration) / f64::from(dt)).ceil() as u32;
    assert!(
        open_at.abs_diff(expected + 1) <= 1,
        "opens over the animation"
    );
    assert_eq!(events.get(1).map(|e| (e.0, e.2)), Some((300, false)));
    assert_eq!(time(&world), 0.0, "closed again");
}

#[test]
fn cargo_capacities_and_the_tractor_refusals() {
    use game_sim::equip::Equip;
    use game_sim::equip::misc::TractorFailure;
    use game_sim::object::world::{LootSpawn, ScanResult};
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no cargo");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let hold = world.cargo_hold_size(ship).expect("a hold");
    let free = world.cargo_hold_remaining(ship).expect("room");
    println!("hold {free} of {hold}");
    assert_eq!(hold, 25.0);
    assert_eq!(world.repair_kit_capacity_remaining(ship), Some(12));
    assert_eq!(world.shield_battery_capacity_remaining(ship), Some(12));
    let ammo = create_id(b"ge_s_cm_01_ammo");
    let max_ammo = world.data().constants.general.max_player_ammo;
    let carried = |w: &game_sim::object::World| {
        w.get(ship).and_then(|o| o.as_equipped()).and_then(|eq| {
            eq.equipment
                .iter()
                .find(|e| e.arch_id == ammo)
                .and_then(|e| match &e.kind {
                    EquipKind::Cargo(c) => Some(c.count.cast_signed()),
                    _ => None,
                })
        })
    };
    let have = carried(&world).unwrap_or(0);
    assert_eq!(
        world.ammo_capacity_remaining(ship, ammo),
        Some(if have > max_ammo { 0 } else { max_ammo - have })
    );
    assert_eq!(world.ammo_capacity_remaining(ship, 0), Some(-1));
    let gold = create_id(b"commodity_gold");
    let gold_space = world.space_for_cargo_type(ship, gold).expect("a ship");
    assert_eq!(gold_space, free.floor() as i32, "gold takes 1 per unit");
    let spawn = |w: &mut game_sim::object::World, contents: &[u8]| {
        w.spawn_loot(
            system,
            &LootSpawn {
                archetype: create_id(b"ge_s_cm_01_ammo_crate"),
                contents: create_id(contents),
                units: 5,
                contents_hit_pts: 10.0,
                owner: 0,
                position: Vector::new(15000.0, 3000.0, -25060.0),
                velocity: Vector::ZERO,
                ..LootSpawn::default()
            },
        )
        .expect("loot spawns")
    };
    let tractor = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| eq.equipment.first(types::TRACTOR))
        .map(|e| e.id)
        .expect("a tractor");
    let ammo_loot = spawn(&mut world, b"ge_s_cm_01_ammo");
    let gold_loot = spawn(&mut world, b"commodity_gold");
    assert_eq!(
        world.tractor_verify_target(ship, tractor, Some(ammo_loot)),
        TractorFailure::Ok
    );
    assert_eq!(
        world.tractor_verify_target(ship, tractor, Some(gold_loot)),
        TractorFailure::Ok
    );
    // A full stack of countermeasures: no room for more ammunition.
    let add = |w: &mut game_sim::object::World, id: u16, arch: u32, count: u32| {
        let a = w
            .data()
            .archetypes
            .equipment
            .get(&arch)
            .cloned()
            .expect("an archetype");
        let item = Equip::cargo(id, &a, false, 1.0, count);
        w.get_mut(ship)
            .and_then(|o| o.as_equipped_mut())
            .expect("equipped")
            .equipment
            .add(item);
    };
    if have == 0 {
        add(&mut world, 0x4000, ammo, max_ammo.cast_unsigned());
    } else if let Some(eq) = world.get_mut(ship).and_then(|o| o.as_equipped_mut()) {
        for e in eq.equipment.iter_mut() {
            if let (true, EquipKind::Cargo(c)) = (e.arch_id == ammo, &mut e.kind) {
                c.count = max_ammo.cast_unsigned();
            }
        }
    }
    assert_eq!(world.ammo_capacity_remaining(ship, ammo), Some(0));
    assert_eq!(
        world.tractor_verify_target(ship, tractor, Some(ammo_loot)),
        TractorFailure::AmmoFull
    );
    // Gold to the brim: the hold is full.
    let left = world.cargo_hold_remaining(ship).expect("room");
    add(&mut world, 0x4001, gold, left.ceil() as u32);
    assert_eq!(world.cargo_hold_remaining(ship), Some(0.0));
    assert_eq!(world.space_for_cargo_type(ship, gold), Some(0));
    assert_eq!(
        world.tractor_verify_target(ship, tractor, Some(gold_loot)),
        TractorFailure::CargoFull
    );

    // The cargo scan of another ship lists its equipment and cargo.
    let other = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25200.0));
    let scanner = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| eq.equipment.first(types::SCANNER))
        .map(|e| e.id)
        .expect("a scanner");
    let (result, list) = world.scan_cargo(ship, scanner, Some(other));
    println!("cargo scan {result:?}: {} items", list.len());
    assert_eq!(result, ScanResult::Complete);
    let items = world
        .get(other)
        .and_then(|o| o.as_equipped())
        .map_or(0, |eq| eq.equipment.traverse(u32::MAX, false).len());
    assert!(!list.is_empty() && list.len() <= items);
    assert!(list.iter().any(|e| e.equipped && e.hardpoint.is_some()));
    assert_eq!(
        world.scan_cargo(ship, scanner, None).0,
        ScanResult::NoTarget
    );
    let far = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -45000.0));
    assert_eq!(
        world.scan_cargo(ship, scanner, Some(far)).0,
        ScanResult::TooFar
    );
}

#[test]
fn wingmen_hold_their_slots_and_a_follower_follows() {
    use game_sim::ai::behavior::{DirectiveOp, FollowOp, GotoOp, ids};
    use game_sim::ai::state_graph::GraphType;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to fly");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let leader = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let wing = fighter(&mut world, system, Vector::new(14955.0, 3000.0, -24986.0));
    let follower = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -24700.0));
    let graphs = &world.data().state_graphs;
    let lead_graph = graphs.find(b"FIGHTER", GraphType::Leader);
    let escort_graph = graphs.find(b"FIGHTER", GraphType::Escort);
    assert!(escort_graph >= 0 && escort_graph != lead_graph);
    world.submit_state(leader, lead_graph, None);
    world.submit_state(wing, escort_graph, None);
    world.submit_state(follower, lead_graph, None);
    // The leader leads itself, then the wingman joins at its slot.
    assert_eq!(
        world.update_formation_state(leader, Some(leader), Vector::ZERO),
        0
    );
    let offset = Vector::new(-45.0, 0.0, 14.0);
    assert_eq!(world.update_formation_state(wing, Some(leader), offset), 0);
    let lv = world.ai_view(leader).unwrap();
    let wv = world.ai_view(wing).unwrap();
    assert_eq!(lv.formation_followers, vec![wv.id]);
    assert_eq!(wv.formation_leader, Some(lv.id));
    assert_eq!(wv.formation_offset, Some(offset));
    let goto = GotoOp {
        kind: 1,
        destination: Vector::new(15000.0, 3000.0, -28000.0),
        range: 100.0,
        no_cruise: 1,
        ..GotoOp::default()
    };
    assert_eq!(world.submit_directive(leader, &DirectiveOp::Goto(goto)), 1);
    let follow = FollowOp {
        target: lv.id,
        offset: Vector::new(60.0, 0.0, 120.0),
        ..FollowOp::default()
    };
    assert_eq!(
        world.submit_directive(follower, &DirectiveOp::Follow(follow)),
        1
    );
    for _ in 0..600 {
        world.step(system, 1.0 / 30.0);
    }
    let behavior = |h| world.behavior_manager(h).unwrap().state.behavior;
    assert_eq!(behavior(wing), ids::FORMATION);
    assert_eq!(behavior(follower), ids::FOLLOW);
    let (lp, wp, fp) = (
        world.inspect(leader).unwrap().position,
        world.inspect(wing).unwrap().position,
        world.inspect(follower).unwrap().position,
    );
    // The leader has flown; the wingman keeps near its slot and the
    // follower near its offset (both in the leader's frame, facing -Z).
    assert!(f64::from(lp.z) < -26000.0, "leader at {lp:?}");
    let near = |p: Vector, x: f64, z: f64| {
        let dx = f64::from(p.x) - (f64::from(lp.x) + x);
        let dz = f64::from(p.z) - (f64::from(lp.z) + z);
        (dx * dx + dz * dz).sqrt() < 150.0
    };
    assert!(near(wp, -45.0, 14.0), "wingman at {wp:?}, leader {lp:?}");
    assert!(near(fp, 60.0, 120.0), "follower at {fp:?}, leader {lp:?}");
    assert_eq!(world.ai_view(follower).unwrap().follow_leader, Some(lv.id));
}

#[test]
fn a_turret_joint_takes_the_narrower_hardpoint_limits() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no cruiser");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"li_cruiser"),
        create_id(b"li_n_li_cruiser"),
        Vector::new(15000.0, 3000.0, -25000.0),
        Matrix::IDENTITY,
    );
    let cruiser = world.spawn_ship(system, &spawn).expect("li_cruiser spawns");
    // `ConnectAttachedHardpoints`: the ship's turret hardpoint turns 160
    // degrees either way, the turret's own connector a full turn; the
    // joint keeps the narrower range (the oracle's engine limits).
    let turret = world.turret_geometry(cruiser, 40).expect("a turret");
    println!("yaw {:?} pitch {:?}", turret.yaw, turret.pitch);
    assert_eq!(turret.yaw, Some((-2.792_529_8, 2.792_52)));
    assert_eq!(turret.pitch, Some((0.0, 1.570_779_9)));
}

/// The armed field mines of a system and their intruder counts.
fn mine_counts(world: &game_sim::object::World, system: u32) -> Vec<i32> {
    rocks(world, system)
        .into_iter()
        .filter_map(|h| match &world.get(h)?.data {
            game_sim::object::KindData::Asteroid(a) => a.armed.as_ref().map(|m| m.intruders),
            _ => None,
        })
        .collect()
}

/// `MedMine::deleted` uncounts a ship that is destroyed inside a mine's
/// phantom: the leave event comes after the world has reaped the ship's
/// object, and the mine still drops its count (the C++ reads the class of
/// the object while it is being deleted).
#[test]
fn a_field_mine_uncounts_a_ship_destroyed_inside_it() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no mine field");
        return;
    };
    // he01's Zone_he01_zone21 is filled with mine_spike1 mines (its centre
    // is excluded; 8 km south of it the cubes fill).
    let system = create_id(b"he01");
    world.load_system(system);
    assert!(world.load_asteroid_fields(system) > 0);
    let ship = fighter(&mut world, system, Vector::new(81640.0, 0.0, -5950.0));
    let mut counted = false;
    for _ in 0..60 {
        world.step(system, 1.0 / 30.0);
        if mine_counts(&world, system).iter().any(|&n| n > 0) {
            counted = true;
            break;
        }
    }
    let armed = mine_counts(&world, system).len();
    println!("{armed} armed mines; the ship counted: {counted}");
    assert!(armed > 0, "the field arms its mines around the ship");
    assert!(counted, "a mine's phantom counts the ship");
    world.destroy(ship, 0);
    for _ in 0..3 {
        world.step(system, 1.0 / 30.0);
    }
    assert!(world.get(ship).is_none_or(|o| o.dead));
    let counts = mine_counts(&world, system);
    assert!(!counts.is_empty(), "the mines are still there");
    assert!(
        counts.iter().all(|&n| n == 0),
        "every mine uncounted the destroyed ship: {counts:?}"
    );
}

/// The near-solar pass (`StarSystem_UpdateNearShips`) over a server's
/// scan list: the list the server fills is capped at 0x800 entries
/// before the always-updated entries of the system join it, each item
/// drops only the first later repeat of itself, and without a partition
/// the pass updates nothing.
#[test]
fn the_near_solar_pass_caps_and_deduplicates_the_scan_list() {
    use game_sim::object::ObjHandle;
    use game_sim::object::world::ServerHooks;
    use std::collections::BTreeMap;

    struct Near {
        list: Option<Vec<ObjHandle>>,
        updates: BTreeMap<ObjHandle, u32>,
    }
    impl ServerHooks for Near {
        fn near_solars(
            &mut self,
            _world: &game_sim::object::World,
            _system: u32,
        ) -> Option<Vec<ObjHandle>> {
            self.list.clone()
        }
        fn object_update(
            &mut self,
            _world: &mut game_sim::object::World,
            object: ObjHandle,
            _dt: f32,
        ) -> bool {
            *self.updates.entry(object).or_default() += 1;
            true
        }
    }

    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no near-solar pass");
        return;
    };
    let system = create_id(b"he01");
    let other = create_id(b"he02");
    let (planet, station) = (create_id(b"he01_01"), create_id(b"he01_14"));
    let made =
        world.load_system_solars_where(system, |s| s.nickname == planet || s.nickname == station);
    let a = world.find(planet).expect("he01_01 spawns");
    let b = world.find(station).expect("he01_14 spawns");
    assert_eq!(made.len(), 2);
    let elsewhere = *world
        .load_system_solars_where(other, |s| s.nickname == create_id(b"he02_01"))
        .first()
        .expect("he02_01 spawns");
    world.add_always_update(b);
    world.add_always_update(elsewhere);
    let frame = |world: &mut game_sim::object::World, list: Option<Vec<ObjHandle>>| {
        let mut hooks = Near {
            list,
            updates: BTreeMap::new(),
        };
        world.step_with(system, 0.05, &mut hooks);
        let count = |h: ObjHandle| hooks.updates.get(&h).copied().unwrap_or(0);
        (count(a), count(b), count(elsewhere))
    };
    // A full list: `ListD4`'s entry has no room; 0x800 entries of one
    // solar update 0x400 times. The other system's entry is never listed.
    assert_eq!(frame(&mut world, Some(vec![a; 0x800])), (0x400, 0, 0));
    // One short of full: the entry joins.
    assert_eq!(frame(&mut world, Some(vec![a; 0x7ff])), (0x400, 1, 0));
    // A longer list is cut at the capacity first.
    assert_eq!(frame(&mut world, Some(vec![a; 0x900])), (0x400, 0, 0));
    // Three listings of a and b's two (near one player and queued once):
    // two updates and one.
    assert_eq!(frame(&mut world, Some(vec![a, b, a, a])), (2, 1, 0));
    // No partition: nothing, the always-updated entry included.
    assert_eq!(frame(&mut world, None), (0, 0, 0));
    // The world alone (`NoServerHooks`' empty list): only the
    // always-updated entry.
    assert_eq!(frame(&mut world, Some(Vec::new())), (0, 1, 0));
}

/// The player's landing ship and its dock outlive the server's unload of
/// their system in single player (O64, D2043): the reference's unload
/// deletes only the server's wrappers, and the client runs `Action_Land`
/// on its own `CObject`s. Marked objects are handed over with their bodies
/// under new handles, the others go, and the system's physics world stays
/// until the client lets go of the last held one.
#[test]
fn a_marked_ship_and_dock_are_handed_over_at_the_unload() {
    let config = WorldConfig {
        single_player: true,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let Some(mut world) = support::world::world(config) else {
        println!("outdir/ is missing: nothing to unload");
        return;
    };
    let system = create_id(b"he01");
    let ring = create_id(b"he01_02_dock_ring");
    world.load_system_solars_where(system, |s| s.nickname == ring);
    let dock = world.find(ring).expect("he01_02_dock_ring spawns");
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let other = fighter(&mut world, system, Vector::new(16000.0, 3000.0, -25000.0));
    let ship_id = world.get(ship).expect("the ship").simple.id;
    world.hold_for_client(ship);
    world.hold_for_client(dock);

    assert_eq!(world.unload_system(system), 3);
    assert!(!world.system_loaded(system));
    assert!(world.get(ship).is_none() && world.find(ship_id).is_none());
    assert!(world.get(other).is_none(), "an unmarked object goes");
    let held_ship = world.held_handle(ship_id).expect("the ship is held");
    let held_dock = world.held_handle(ring).expect("the dock is held");
    assert!(world.body(held_ship).is_some() && world.body(held_dock).is_some());
    assert!(
        world.physics(system).is_some(),
        "the physics stay with them"
    );
    let mut handed = world.take_handed_over();
    handed.sort();
    let mut want = vec![(dock, held_dock), (ship, held_ship)];
    want.sort();
    assert_eq!(handed, want, "the client's records can follow them");

    assert!(world.release_held(held_ship));
    assert!(world.physics(system).is_some(), "the dock is still held");
    world.release_all_held();
    assert!(!world.release_held(held_dock), "nothing left to release");
    assert!(world.get(held_dock).is_none());
    assert!(world.physics(system).is_none(), "gone with the last");
}

/// PT324: the client hears of an item shot off a ship after the server has
/// unloaded the system (the shot fell in the tick the player landed in).
/// The piece comes off the ship the client still holds; the system stays
/// unloaded, so that the next entry starts it whole and a ship can launch.
#[test]
fn a_piece_that_comes_off_after_the_unload_leaves_the_system_unloaded() {
    let config = WorldConfig {
        single_player: true,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let Some(mut world) = support::world::world(config) else {
        println!("outdir/ is missing: nothing to unload");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let id = world.get(ship).expect("the ship").simple.id;
    let gun = world.unguided_guns(ship)[0];
    world.hold_for_client(ship);
    world.unload_system(system);
    let held = world.held_handle(id).expect("the ship is held");

    let mut list = game_sim::object::damage::DamageList::default();
    list.add_damage_entry(gun, 0.0, game_sim::equip::Fate::Separated);
    let (separations, _) = world.client_destroy_equipment(held, &list);
    assert_eq!(separations.len(), 1, "the gun comes off");
    let piece = separations[0].piece;
    assert!(world.body(piece).is_some(), "a piece that drifts");
    assert!(!world.system_loaded(system), "the system stays unloaded");

    // The space state's end: its pieces, then what it held.
    world.retire_client_object(piece);
    world.reap();
    assert!(world.get(piece).is_none(), "the piece goes");
    world.release_all_held();
    assert!(world.physics(system).is_none(), "gone with the last");

    // The next entry.
    world.load_system(system);
    assert!(world.physics(system).is_some(), "started again");
    let next = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    assert!(world.body(next).is_some(), "a ship launches");
    assert_eq!(world.objects_in(system), vec![next]);
}

/// PT200: a ship whose landing the server announced is gone for the server
/// and its NPCs at the server's destroy, but stays in the client's list,
/// which the player's ship scans: that ship keeps it as contact and as
/// target, over the reap, until the client lets go of it.
#[test]
fn a_landing_ship_stays_the_players_contact_and_target() {
    let config = WorldConfig {
        single_player: true,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let Some(mut world) = support::world::world(config) else {
        println!("outdir/ is missing: nothing lands");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let [me, npc, lander, other] = [0.0, 300.0, 600.0, 900.0].map(|x| {
        fighter(
            &mut world,
            system,
            Vector::new(15000.0 + x, 3000.0, -25000.0),
        )
    });
    let id_of = |w: &game_sim::object::World, h| w.get(h).map(|o| o.simple.id);
    let id = id_of(&world, lander).expect("the ship that lands");
    world.get_mut(me).expect("the player's").simple.owner_player = 1;
    for h in [me, npc] {
        let ship = world.get_mut(h).and_then(|o| o.as_ship_mut());
        ship.expect("a ship").target = Some(lander);
    }
    // What a ship has: the lander among its contacts, and its target.
    let seen = |w: &mut game_sim::object::World, h| {
        w.step(system, 1.0 / 30.0);
        let contacts = w.scan_list(h).into_iter();
        let contact = contacts.filter_map(|c| id_of(w, c)).any(|c| c == id);
        let target = w.get(h).and_then(|o| o.as_ship()?.target);
        (contact, target.and_then(|t| id_of(w, t)))
    };
    assert_eq!(seen(&mut world, me), (true, Some(id)));
    assert_eq!(seen(&mut world, npc), (true, Some(id)));

    world.hold_landing_for_client(lander);
    world.destroy(lander, 0);
    assert_eq!(seen(&mut world, me), (true, Some(id)), "before the reap");
    world.reap();
    assert_eq!(world.find(id), None, "gone for the server");
    assert_eq!(world.find_for_client(id), world.held_handle(id));
    for _ in 0..3 {
        assert_eq!(seen(&mut world, me), (true, Some(id)));
        assert_eq!(seen(&mut world, npc), (false, None));
    }
    let held = world.held_handle(id).expect("held for the client");
    assert!(world.release_held(held));
    assert_eq!(seen(&mut world, me), (false, None));

    // A destroyed ship is neither, though the client holds it too.
    let id = id_of(&world, other).expect("the other ship");
    world.hold_for_client(other);
    world.destroy(other, 0);
    world.reap();
    assert!(world.held_handle(id).is_some());
    assert_eq!(world.find_for_client(id), None);
}

/// Single player's hand-over of a destroyed object to the client (decision
/// O64). A fighter the server announced (`hold_for_client`) and destroyed
/// is not freed by the reap: it leaves the server (its old handle and its
/// id read as gone) but goes on under a new handle that `held_handle`
/// answers, with its body and instance tree, through later reaps, until
/// the client releases it, which frees it. The shatter still cuts the held
/// object's tree. Without the hand-over, outside single player, or without
/// an announcement, the reap frees the object as before.
#[test]
fn a_destroyed_object_is_held_for_the_single_player_client() {
    let config = WorldConfig {
        single_player: true,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let Some(mut world) = support::world::world(config) else {
        println!("outdir/ is missing: nothing to hand over");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let id = world.get(ship).expect("the fighter").simple.id;
    let instance = world
        .get(ship)
        .and_then(|o| o.engine.instance)
        .expect("its instance");

    world.hold_for_client(ship);
    world.destroy(ship, 0);
    world.reap();
    assert!(
        world.get(ship).is_none(),
        "the server's handle reads as gone"
    );
    assert_eq!(world.find(id), None, "and so does its id");
    let held = world.held_handle(id).expect("held for the client");
    assert_ne!(held, ship, "under a new handle");
    let o = world.get(held).expect("the held object");
    assert!(o.dead);
    assert_eq!(o.engine.instance, Some(instance), "its instance tree stays");
    assert_eq!(world.object_of_instance(instance), Some(held));
    assert!(world.body(held).is_some(), "its body stays");
    world.reap();
    assert!(world.get(held).is_some(), "later reaps leave it");

    // The client's explosion can still shatter it.
    let pieces = world.collect_shatter_pieces(held, 20);
    assert!(!pieces.is_empty(), "the held tree is cut into pieces");

    assert!(world.release_held(held));
    assert!(world.get(held).is_none(), "released: freed");
    assert_eq!(world.held_handle(id), None);
    assert!(
        world.scene().instance_archetype(instance).is_none(),
        "its instance with it"
    );
    assert!(!world.release_held(held));

    // Without an announcement the reap frees the object.
    let other = fighter(&mut world, system, Vector::new(16000.0, 3000.0, -25000.0));
    let other_id = world.get(other).expect("a fighter").simple.id;
    world.destroy(other, 0);
    world.reap();
    assert!(world.get(other).is_none());
    assert_eq!(world.held_handle(other_id), None);

    // Outside single player, or without the hand-over, nothing is held.
    for config in [
        WorldConfig {
            client_hand_over: true,
            ..WorldConfig::default()
        },
        WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        },
    ] {
        let Some(mut world) = support::world::world(config) else {
            return;
        };
        world.load_system(system);
        let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
        let id = world.get(ship).expect("a fighter").simple.id;
        world.hold_for_client(ship);
        world.destroy(ship, 0);
        world.reap();
        assert!(world.get(ship).is_none());
        assert_eq!(world.held_handle(id), None, "{config:?}");
    }
}

/// A destroyed ship's engine pushes on after the hand-over until the
/// client's death destroys it (o1 f12459, ship 28): the reference's destroy
/// disables no controller, `~CEqObj` does. The server drives it no more:
/// its handle and id are gone, and its step leaves the held ship's controls
/// alone. The engine stops with the death, and a release frees the ship.
/// The player's ship goes the same way (PT85), and alone keeps its behaviour
/// manager (`EqObj::destroy_notify`): a new one would draw from the shared
/// `rand`.
#[test]
fn a_destroyed_ships_engine_pushes_until_the_clients_death() {
    for owner in [0, 1] {
        let config = WorldConfig {
            single_player: true,
            server_physics: false,
            client_hand_over: true,
            ..WorldConfig::default()
        };
        let Some(mut world) = support::world::world(config) else {
            println!("outdir/ is missing: nothing to destroy");
            return;
        };
        let system = create_id(b"he01");
        world.load_system(system);
        let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
        let id = world.get(ship).expect("the fighter").simple.id;
        let throttle = |world: &game_sim::object::World, h| {
            world
                .get(h)
                .and_then(|o| o.as_ship())
                .map(|s| s.flight.throttle)
        };
        let speed = |world: &game_sim::object::World, h| {
            let v = world.velocity(h);
            (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
        };
        let o = world.get_mut(ship).expect("the fighter");
        o.simple.owner_player = owner;
        o.as_ship_mut().expect("a ship").flight.throttle = 0.5;
        let dt = 1.0 / 30.0;
        for _ in 0..240 {
            world.update_object(ship, dt, 0);
            world.step_physics(system, dt);
        }
        let steady = speed(&world, ship);
        assert!(steady > 20.0, "it flies: {steady}");
        assert!(world.ensure_behavior_manager(ship));
        // The new manager's state graph throttles it down.
        let o = world.get_mut(ship).and_then(|o| o.as_ship_mut());
        o.expect("a ship").flight.throttle = 0.5;

        world.hold_for_client(ship);
        world.destroy(ship, 0);
        world.reap();
        let held = world.held_handle(id).expect("held for the client");
        assert!(world.get(ship).is_none() && world.find(id).is_none());
        assert!(world.behavior_manager(ship).is_none());
        assert_eq!(world.behavior_manager(held).is_some(), owner != 0);
        for _ in 0..3 {
            world.step(system, dt);
            world.step_physics(system, dt);
        }
        let coasting = speed(&world, held);
        assert_eq!(throttle(&world, held), Some(0.5), "nobody steers it");
        assert!(
            (coasting - steady).abs() < steady * 0.01,
            "{steady} to {coasting}"
        );

        // The client's death destroys the engine: no more thrust.
        let _ = world.client_explode_equipped(held);
        for _ in 0..30 {
            world.step_physics(system, dt);
        }
        let dead = speed(&world, held);
        assert!(dead < steady * 0.1, "{steady} to {dead}");
        assert!(world.release_held(held));
        assert!(world.get(held).is_none());
        world.step_physics(system, dt);
    }
}

#[test]
fn an_object_reads_its_radius_from_its_root_instance() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to spawn");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let solars = world.load_system_solars(system);
    let ship = fighter(&mut world, system, Vector::new(0.0, 0.0, 5000.0));
    let radius = |h| world.centered_radius(h).expect("an object").0;
    // The server's render manager has no VMesh plugin: a ship's root
    // instance gets no sphere.
    assert_eq!(radius(ship), 0.0);
    // The sun at the origin is a Sphere mesh, and large.
    let sun = solars
        .iter()
        .copied()
        .find(|&h| {
            world
                .get(h)
                .is_some_and(|o| o.engine.position == Vector::ZERO)
        })
        .expect("he01's sun");
    assert!(radius(sun) > 200.0, "the sun's radius: {}", radius(sun));
    let sized = solars.iter().filter(|&&h| radius(h) > 0.0).count();
    println!("{sized} of {} solars have a radius", solars.len());
}

/// Ship 16's bullet in the opening's fight at Freeport 7 (m01a's
/// `fp7base`): each frame's ray, 3.634 long, from where the bullet was to
/// where it is. The one that crosses the outer part's face hits that part
/// (as the C++ client does), not the part behind it a few frames later.
#[test]
fn a_bullets_short_rays_hit_the_freeport_part_they_cross() {
    use game_sim::object::world::SolarSpawn;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no freeport");
        return;
    };
    let system = create_id(b"RELAYSEVEN_system");
    world.load_system(system);
    let station = world
        .spawn_solar(
            system,
            &SolarSpawn {
                archetype: create_id(b"freeport7"),
                nickname: create_id(b"test_fp7"),
                position: Vector::new(3600.0, 1000.0, -21000.0),
                orientation: Matrix::IDENTITY,
                ..SolarSpawn::default()
            },
        )
        .expect("the freeport spawns");
    let system = world.get(station).unwrap().physical.system;
    let physics = world.physics(system).expect("its physics");
    // The bullet's positions on frames 1330 to 1336 of the trial.
    let path = [
        (3745.696, 949.8238, -21110.094),
        (3742.7842, 950.6933, -21108.102),
        (3739.8723, 951.5628, -21106.11),
        (3736.9604, 952.4323, -21104.117),
        (3734.0486, 953.3018, -21102.125),
        (3731.1367, 954.1713, -21100.133),
        (3728.2249, 955.0408, -21098.14),
    ]
    .map(|(x, y, z)| Vector::new(x, y, z));
    let mut hit_frames = Vec::new();
    for (frame, ray) in (1331..).zip(path.windows(2)) {
        let hits = physics.find_ray_collisions(ray[0], ray[1], 8);
        if let Some(h) = hits.first() {
            hit_frames.push((frame, h.part_id));
        }
    }
    assert_eq!(hit_frames, vec![(1335, 52_548_902)]);
}

/// A collision group destroyed with the separated fate splits off its
/// owner (`CArchGroup::Destroy`, `PhySys_SplitInstance`): Freeport 7's
/// group 5, as the opening's fight breaks it at frame 1375, becomes a
/// piece of its own with a body of its part, the parts the base no longer
/// has, flung by the group's child impulse.
#[test]
fn a_separated_group_splits_off_its_owner() {
    use game_sim::equip::Fate;
    use game_sim::object::damage::{DamageEntry, DamageList};
    use game_sim::object::world::SolarSpawn;
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: no freeport");
        return;
    };
    let system = create_id(b"RELAYSEVEN_system");
    world.load_system(system);
    let station = world
        .spawn_solar(
            system,
            &SolarSpawn {
                archetype: create_id(b"freeport7"),
                nickname: create_id(b"test_fp7"),
                position: Vector::new(3600.0, 1000.0, -21000.0),
                orientation: Matrix::IDENTITY,
                ..SolarSpawn::default()
            },
        )
        .expect("the freeport spawns");
    let parts_before = world.get(station).unwrap().physical.part_map.len();
    let list = DamageList {
        entries: vec![DamageEntry {
            sub_obj_id: 5,
            hit_pts: 0.0,
            fate: Fate::Separated,
        }],
        ..DamageList::default()
    };
    // The server's part in single player writes the hit points only.
    world.apply_damage_list(station, &list);
    let (separations, in_place) = world.client_destroy_groups(station, &list);
    assert_eq!(separations.len(), 1, "{separations:?}");
    assert!(in_place.is_empty(), "a separation is no notify(8)");
    let s = separations[0];
    assert_eq!((s.owner, s.group), (station, 5));
    assert_ne!(s.debris_type, 0);
    let piece = world.get(s.piece).expect("the piece");
    assert!(piece.physical.body.is_some(), "the piece's body");
    let moved = piece.physical.part_map.len();
    assert!(moved > 0);
    assert_eq!(
        world.get(station).unwrap().physical.part_map.len(),
        parts_before - moved
    );
    // The child impulse (700 up for this group) moves it from the next
    // step on.
    world.step(system, 1.0 / 30.0);
    let speed = world.velocity(s.piece);
    assert!(speed.y > 1.0, "the child impulse: {speed:?}");
    // A second list for the same group does nothing.
    let (again, in_place) = world.client_destroy_groups(station, &list);
    assert!(again.is_empty() && in_place.is_empty());
}

/// In single player a freeport group destroyed with the `disappear` fate
/// (3) goes in place on the client's list: `notify(8)` before
/// `DetachInstanceInPlace`, reported with the group's instances and their
/// world transforms, which are gone from the scene afterwards.
#[test]
fn a_group_gone_in_place_is_reported_with_its_parts_where_they_stood() {
    use game_sim::equip::Fate;
    use game_sim::object::damage::{DamageEntry, DamageList};
    use game_sim::object::world::SolarSpawn;
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: no freeport");
        return;
    };
    let system = create_id(b"RELAYSEVEN_system");
    world.load_system(system);
    let station = world
        .spawn_solar(
            system,
            &SolarSpawn {
                archetype: create_id(b"freeport7"),
                nickname: create_id(b"test_fp7"),
                position: Vector::new(3600.0, 1000.0, -21000.0),
                orientation: Matrix::IDENTITY,
                ..SolarSpawn::default()
            },
        )
        .expect("the freeport spawns");
    let list = DamageList {
        entries: vec![DamageEntry {
            sub_obj_id: 5,
            hit_pts: 0.0,
            fate: Fate::HealthProxy,
        }],
        ..DamageList::default()
    };
    world.apply_damage_list(station, &list);
    let (separations, in_place) = world.client_destroy_groups(station, &list);
    assert!(separations.is_empty());
    assert_eq!(in_place.len(), 1, "{in_place:?}");
    let detach = &in_place[0];
    assert_eq!(detach.owner, station);
    assert!(!detach.instances.is_empty());
    // The parts stood at the station, a few hundred metres off its centre.
    let (_, root_frame) = detach.instances[0];
    let t = root_frame.translation;
    let d = [t.x - 3600.0, t.y - 1000.0, t.z + 21000.0];
    assert!(d.iter().all(|v| v.abs() < 2000.0), "{root_frame:?}");
    // The server's own destroys report nothing.
    let (again, none) = world.client_destroy_groups(station, &list);
    assert!(again.is_empty() && none.is_empty());
}

/// Two ships of a kind share the collision shapes of their model
/// (`Surfaces`). One loses its wings with their hulls; the rays meet the
/// other one in the same places and parts as before, and so does one made
/// afterwards.
#[test]
fn a_ship_that_loses_a_wing_leaves_its_twin_whole() {
    use game_sim::equip::Fate;
    use game_sim::object::damage::{DamageEntry, DamageList};
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no ship");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let places = [
        Vector::new(15000.0, 3000.0, -25000.0),
        Vector::new(15500.0, 3000.0, -25000.0),
    ];
    // Without the shield, which is around all of a ship.
    let bare = |world: &mut World, at| {
        let ship = fighter(world, system, at);
        let equipped = world.get(ship).unwrap().as_equipped().unwrap();
        let shields = equipped.equipment.iter();
        let entries = shields
            .filter(|e| matches!(e.kind, EquipKind::Shield(_)))
            .map(|e| DamageEntry {
                sub_obj_id: e.id,
                hit_pts: 0.0,
                fate: Fate::None,
            })
            .collect::<Vec<_>>();
        world.client_apply_damage_entries(ship, &entries, false);
        ship
    };
    let [loser, twin] = places.map(|at| bare(&mut world, at));
    // Rays down through a grid over the ship: the part each meets first and
    // where.
    let rays = |world: &World, ship: ObjHandle| {
        let at = world.get(ship).unwrap().engine.position;
        let physics = world.physics(system).unwrap();
        let mut met = Vec::new();
        for x in -40..=40 {
            for z in -40..=40 {
                let (x, z) = (at.x + x as f32 * 0.5, at.z + z as f32 * 0.5);
                let (from, to) = (
                    Vector::new(x, at.y + 60.0, z),
                    Vector::new(x, at.y - 60.0, z),
                );
                let hits = physics.find_ray_collisions(from, to, 1);
                let first = hits.first().filter(|h| h.user_key == ship.to_key());
                met.push(first.map(|h| (h.part_id, h.point.y.to_bits())));
            }
        }
        met
    };
    let count = |met: &[Option<(u32, u32)>]| met.iter().flatten().count();
    let (whole, twins) = (rays(&world, loser), rays(&world, twin));
    assert!(count(&whole) > 100, "{} rays", count(&whole));
    assert_eq!(count(&whole), count(&twins), "of one kind");
    let mass = world.mass(twin);

    let groups = &world.get(loser).unwrap().as_equipped().unwrap().arch_groups;
    let wings: Vec<_> = groups
        .iter()
        .filter(|g| g.separable && g.root_instance.is_some())
        .map(|g| DamageEntry {
            sub_obj_id: g.id,
            hit_pts: 0.0,
            fate: Fate::Separated,
        })
        .collect();
    assert!(!wings.is_empty(), "wings");
    world.apply_damage_list(
        loser,
        &DamageList {
            entries: wings,
            ..DamageList::default()
        },
    );
    let left = rays(&world, loser);
    println!(
        "{} rays met the ship, {} without its wings",
        count(&whole),
        count(&left)
    );
    assert!(count(&left) < count(&whole), "the wings' hulls are gone");
    assert_eq!(rays(&world, twin), twins, "the twin's are where they were");
    assert_eq!(world.mass(twin).to_bits(), mass.to_bits());
    // A third one of the kind, made afterwards, is whole too.
    let third = bare(&mut world, Vector::new(16000.0, 3000.0, -25000.0));
    assert_eq!(count(&rays(&world, third)), count(&whole));
}

/// A ship made with lost wings (`CEqObj::load_arch_groups`, then
/// `DestroyDeadGroups`) is the ship that lost them in flight: rays meet the
/// same parts, and the same damage caps are on it. The equipment comes
/// after the groups, so what was mounted on a lost wing finds no hardpoint.
#[test]
fn a_ship_made_without_its_wings_is_one_that_lost_them() {
    use game_sim::equip::Fate;
    use game_sim::object::damage::{DamageEntry, DamageList};
    let system = create_id(b"he01");
    let at = Vector::new(15000.0, 3000.0, -25000.0);
    let make = |loadout: u32, groups: Option<Vec<(u16, f32)>>| {
        let mut world = support::world::world(WorldConfig::default())?;
        world.load_system(system);
        let mut spawn = ShipSpawn::new(create_id(b"bh_elite"), loadout, at, Matrix::IDENTITY);
        spawn.collision_groups = groups;
        let ship = world.spawn_ship(system, &spawn).expect("bh_elite spawns");
        Some((world, ship))
    };
    let Some((mut world, ship)) = make(0, None) else {
        println!("outdir/ is missing: no ship");
        return;
    };
    let rays = |world: &World, ship: ObjHandle| {
        let physics = world.physics(system).unwrap();
        let mut met = Vec::new();
        for x in -40..=40 {
            for z in -40..=40 {
                let (x, z) = (at.x + x as f32 * 0.5, at.z + z as f32 * 0.5);
                let from = Vector::new(x, at.y + 60.0, z);
                let to = Vector::new(x, at.y - 60.0, z);
                let hits = physics.find_ray_collisions(from, to, 1);
                let first = hits.first().filter(|h| h.user_key == ship.to_key());
                met.push(first.map(|h| (h.part_id, h.point.y.to_bits())));
            }
        }
        met
    };
    let caps = |world: &World| {
        let mut places: Vec<_> = world
            .objects_in(system)
            .into_iter()
            .filter_map(|h| world.get(h))
            .filter(|o| o.kind == ObjectKind::Object)
            .map(|o| {
                (o.archetype, {
                    let p = o.engine.position;
                    [p.x, p.y, p.z].map(f32::to_bits)
                })
            })
            .collect();
        places.sort_unstable();
        places
    };
    let count = |met: &[Option<(u32, u32)>]| met.iter().flatten().count();
    let whole = rays(&world, ship);
    let groups = &world.get(ship).unwrap().as_equipped().unwrap().arch_groups;
    let off = |g: &game_sim::object::damage::ArchGroup| g.separable && g.root_instance.is_some();
    let health = |g| (g, if off(g) { 0.0 } else { 1.0 });
    let described: Vec<_> = groups.iter().map(health).map(|(g, h)| (g.id, h)).collect();
    let entries: Vec<_> = groups
        .iter()
        .filter(|g| off(g))
        .map(|g| DamageEntry {
            sub_obj_id: g.id,
            hit_pts: 0.0,
            fate: Fate::HealthProxy,
        })
        .collect();
    assert!(!entries.is_empty(), "parts that come off");
    let list = DamageList {
        entries,
        ..DamageList::default()
    };
    world.apply_damage_list(ship, &list);
    let left = rays(&world, ship);
    assert!(count(&left) < count(&whole), "the wings' hulls are gone");
    assert!(!caps(&world).is_empty(), "the breaches have their caps");

    let (made, hurt) = make(0, Some(described.clone())).unwrap();
    assert_eq!(rays(&made, hurt), left);
    assert_eq!(caps(&made), caps(&world));

    let loadout = create_id(b"gd_bh_bh_elite_loadout01");
    let mounted = |groups| {
        let (world, ship) = make(loadout, groups).unwrap();
        let equipment = &world.get(ship).unwrap().as_equipped().unwrap().equipment;
        let on = |e: &&game_sim::equip::Equip| e.mount.as_ref().is_some_and(|m| m.connected);
        (
            equipment.iter().count(),
            equipment.iter().filter(on).count(),
        )
    };
    let (all, on_whole) = mounted(None);
    let (still_all, on_hurt) = mounted(Some(described));
    println!("{all} items, {on_whole} mounted, {on_hurt} without the wings");
    assert_eq!(all, still_all, "each item is there");
    assert!(on_hurt < on_whole, "a lost wing carries nothing");
}

/// On a server a ship's collision group destroyed with the separated fate
/// comes off in the damage list itself (`CArchGroup::Destroy` from
/// `CEqObj::destroy_sub_objs`, D1083): a piece of its own with the group's
/// parts, both pushed apart, the ship too. Nobody takes the piece over, so
/// it goes with the ship (`~CArchGroup`).
#[test]
fn a_servers_ship_is_pushed_by_the_wing_it_loses() {
    use game_sim::equip::Fate;
    use game_sim::object::ObjectKind;
    use game_sim::object::damage::{DamageEntry, DamageList, GroupState};
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no ship");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let groups = &world.get(ship).unwrap().as_equipped().unwrap().arch_groups;
    let wing = groups
        .iter()
        .find(|g| g.separable && g.root_instance.is_some() && g.parent_impulse > 0.0)
        .expect("a wing")
        .clone();
    let parts_before = world.get(ship).unwrap().physical.part_map.len();
    let before = world.objects_in(system);
    let list = |fate| DamageList {
        entries: vec![DamageEntry {
            sub_obj_id: wing.id,
            hit_pts: 0.0,
            fate,
        }],
        ..DamageList::default()
    };
    world.apply_damage_list(ship, &list(Fate::Separated));

    let groups = &world.get(ship).unwrap().as_equipped().unwrap().arch_groups;
    let group = groups.iter().find(|g| g.id == wing.id).unwrap();
    assert_eq!(group.state, GroupState::Destroyed);
    // Beside the piece there are the damage caps of both sides.
    let piece = group.destroyed_obj.expect("the piece");
    assert!(!before.contains(&piece));
    let p = world.get(piece).unwrap();
    assert_eq!((p.kind, p.simple.id), (ObjectKind::Object, 0));
    assert!(p.physical.body.is_some(), "the piece's body");
    let moved = p.physical.part_map.len();
    let o = world.get(ship).unwrap();
    assert!(moved > 0);
    assert_eq!(o.physical.part_map.len(), parts_before - moved);

    // The pushes, opposite each other, from the next step on.
    world.step(system, 1.0 / 30.0);
    let (own, off) = (world.velocity(ship), world.velocity(piece));
    println!("the ship {own:?}, the piece {off:?}");
    assert!(speed(own) > 0.5 && speed(off) > 0.5, "{own:?} {off:?}");
    let along = f64::from(own.x) * f64::from(off.x)
        + f64::from(own.y) * f64::from(off.y)
        + f64::from(own.z) * f64::from(off.z);
    let apart = -along / (speed(own) * speed(off));
    assert!(apart > 0.9, "opposite ways: {own:?} {off:?}");

    // A second list for the same group makes no other piece.
    let count = world.objects_in(system).len();
    world.apply_damage_list(ship, &list(Fate::Separated));
    assert_eq!(world.objects_in(system).len(), count);

    // Well apart, a shot that meets the piece flies on: the server has no
    // object for the piece and drops the contact.
    for _ in 0..900 {
        world.step(system, 1.0 / 30.0);
    }
    let at = world.get(piece).unwrap().engine.position;
    let bullet = world
        .create_bullet(
            system,
            &game_sim::object::world::ProjectileSpawn {
                archetype: create_id(b"veilborn_torpedo01_rtc_ammo"),
                owner: 77,
                position: Vector::new(at.x, at.y + 50.0, at.z),
                orientation: Matrix::IDENTITY,
                velocity: Vector::new(0.0, -300.0, 0.0),
                target: None,
                angular_velocity: Vector::ZERO,
            },
        )
        .expect("the bullet");
    let _ = world.take_events();
    let mut met = false;
    for _ in 0..15 {
        world.step(system, 1.0 / 30.0);
        let met_now = world.physics(system).unwrap().collisions().to_vec();
        met |= met_now
            .iter()
            .any(|c| [c.object_a, c.object_b].contains(&piece.to_key()));
        let told = world.take_events();
        let hit = |e: &WorldEvent| matches!(e, WorldEvent::MunitionHit { .. });
        assert!(!told.iter().any(hit), "no hit is dealt");
    }
    assert!(met, "the shot meets the piece");
    assert!(world.get(bullet).is_some_and(|b| !b.dead), "it flies on");

    world.destroy(ship, 0);
    assert!(world.get(piece).is_some(), "until the ship is freed");
    world.reap();
    assert!(world.get(ship).is_none() && world.get(piece).is_none());
    let left = world.objects_in(system);
    assert!(left.iter().all(|h| before.contains(h) || *h == bullet));
}

/// The client takes over a piece it splits off (`RetreiveDestroyedObj`), in
/// single player and on a remote server's client: the wing flies on when
/// its ship explodes and is freed, as no group holds it any more. The
/// explosion itself splits no group off.
#[test]
fn a_clients_wing_outlives_its_ship() {
    use game_sim::equip::Fate;
    use game_sim::object::damage::{DamageEntry, DamageList};
    for single_player in [true, false] {
        let Some(mut world) = support::world::world(WorldConfig {
            single_player,
            server_physics: false,
            ..WorldConfig::default()
        }) else {
            println!("outdir/ is missing: no ship");
            return;
        };
        let system = create_id(b"he01");
        world.load_system(system);
        let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
        let groups = &world.get(ship).unwrap().as_equipped().unwrap().arch_groups;
        let wing = groups
            .iter()
            .find(|g| g.separable && g.root_instance.is_some())
            .expect("a wing")
            .id;
        let list = DamageList {
            entries: vec![DamageEntry {
                sub_obj_id: wing,
                hit_pts: 0.0,
                fate: Fate::Separated,
            }],
            ..DamageList::default()
        };
        let (separations, _) = world.client_destroy_groups(ship, &list);
        let [separation] = separations.as_slice() else {
            panic!("one wing: {separations:?}");
        };
        let piece = separation.piece;
        let held = |world: &game_sim::object::World| {
            let groups = &world.get(ship).unwrap().as_equipped().unwrap().arch_groups;
            groups.iter().filter_map(|g| g.destroyed_obj).count()
        };
        assert_eq!(held(&world), 0, "the client has the wing");

        let _ = world.client_explode_equipped(ship);
        assert_eq!(held(&world), 0, "the explosion splits no group off");
        world.destroy(ship, 0);
        world.reap();
        assert!(world.get(ship).is_none(), "the ship is freed");
        let o = world.get(piece).expect("the wing flies on");
        assert!(o.physical.body.is_some(), "with its body");
        assert!(world.objects_in(system).contains(&piece));
    }
}

/// A system builds its zone tree at the first question and keeps it
/// (`SYSTEM::BuildZoneTree`): the ships ask it in every step, and a player
/// that enters a base some hundred times. The kept tree answers as one
/// built anew.
#[test]
fn a_system_keeps_its_zone_tree() {
    use game_sim::data::zone::query::Sphere;
    let Some(world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no zones");
        return;
    };
    let universe = &world.data().universe;
    let system = create_id(b"he01");
    let tree = universe.zone_tree(system).expect("Cinderwell");
    assert!(tree.zones.len() > 100, "{} zones", tree.zones.len());
    assert!(std::ptr::eq(tree, universe.zone_tree(system).unwrap()));
    assert!(universe.zone_tree(1).is_none(), "no such system");

    let mut anew = universe.clone();
    anew.systems.get_mut(&system).unwrap().zone_tree = Default::default();
    let mut found = 0;
    for i in 0..200_u16 {
        let along = f32::from(i) * 700.0 - 70_000.0;
        let sphere = Sphere {
            center: Vector::new(along, 0.0, -along * 0.5),
            radius: 3000.0,
        };
        let ask = |u: &game_sim::data::universe::Universe| -> Vec<u32> {
            let zones = u.zones_found(system, |tree, hits| {
                tree.query_sphere(&sphere, hits);
            });
            zones.iter().map(|z| z.nickname).collect()
        };
        assert_eq!(ask(universe), ask(&anew));
        found += ask(universe).len();
    }
    assert!(found > 0);
}

/// `CEqObj::create_behavior_interface(Owner, GraphId)` (the local player's
/// ship of `SpawnPlayerShip`'s slot 92): the first call constructs the
/// manager, with its draws, and gives it the graph; `GetBehaviorManager`
/// afterwards finds it and draws nothing, so the server's `SpaceEnter`
/// adds no draws for a ship the client has already given its manager.
#[test]
fn a_behavior_interface_is_built_once_with_its_graph() {
    use game_sim::ai::state_graph::GraphType;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no manager");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let graph = world.data().state_graphs.find(b"Player", GraphType::Leader);
    assert!(graph >= 0, "the Player graph");

    neuron_core::rng::log_draws(true);
    assert!(world.create_behavior_interface(ship, graph));
    let built = neuron_core::rng::take_draws().len();
    assert!(world.ensure_behavior_manager(ship));
    assert!(world.create_behavior_interface(ship, graph));
    let again = neuron_core::rng::take_draws().len();
    neuron_core::rng::log_draws(false);

    println!("draws: {built} to build, {again} after");
    // The constructor's own: the pathfind manager's three, the system
    // manager's and the behaviour manager's three.
    assert!(built >= 7, "{built}");
    assert_eq!(again, 0);
    let m = world.behavior_manager(ship).expect("a manager");
    assert_eq!(m.state.state_graph.as_ref().map(|g| g.id), Some(graph));
}

/// The world's part of the client's explosion of an equipped object
/// (`FClientEquippedObj::Slot1b0`): a held fighter's items are all
/// destroyed, each connected attached item other than a shield comes off
/// as a piece of its own (an equipment object of the item's archetype,
/// owned by no one, with a body), its archetype's debris type with it, and
/// every collision group is destroyed without separating.
#[test]
fn the_clients_explosion_separates_the_attached_equipment() {
    use game_sim::object::damage::GroupState;
    let config = WorldConfig {
        single_player: true,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let Some(mut world) = support::world::world(config) else {
        println!("outdir/ is missing: nothing to explode");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    let id = world.get(ship).expect("the fighter").simple.id;
    world.hold_for_client(ship);
    world.destroy(ship, 0);
    world.reap();
    let held = world.held_handle(id).expect("held for the client");
    let attached: Vec<(u16, u32)> = world
        .get(held)
        .and_then(|o| o.as_equipped())
        .map(|eq| {
            eq.equipment
                .iter()
                .filter(|e| e.type_bits != types::SHIELD && e.attached.is_some())
                .filter(|e| e.mount.as_ref().is_some_and(|m| m.connected))
                .map(|e| (e.id, e.arch_id))
                .collect()
        })
        .unwrap_or_default();
    assert!(!attached.is_empty());

    let separations = world.client_explode_equipped(held);
    let got: Vec<(u16, u32)> = separations
        .iter()
        .map(|s| {
            let piece = world.get(s.piece).expect("the piece");
            (s.equip, piece.archetype)
        })
        .collect();
    assert_eq!(
        got, attached,
        "each attached item, in the traversal's order"
    );
    for s in &separations {
        assert_eq!(s.owner, held);
        let piece = world.get(s.piece).expect("the piece");
        assert_eq!(piece.kind, ObjectKind::EquipmentObject);
        assert!(matches!(
            piece.data,
            game_sim::object::KindData::EquipmentObject { owner: None, .. }
        ));
        assert!(world.body(s.piece).is_some(), "with a body of its own");
        let arch = world
            .data()
            .archetypes
            .equipment
            .get(&piece.archetype)
            .and_then(|a| a.attached().copied())
            .expect("an attached archetype");
        assert_eq!(s.debris_type, arch.debris_type);
    }
    let eq = world
        .get(held)
        .and_then(|o| o.as_equipped())
        .expect("its equipment");
    assert!(
        eq.equipment.iter().all(|e| e.is_destroyed()),
        "every item destroyed"
    );
    assert!(
        eq.arch_groups
            .iter()
            .all(|g| g.state == GroupState::Destroyed),
        "every group destroyed"
    );
    assert!(
        world.client_explode_equipped(held).is_empty(),
        "nothing is left to come off"
    );
}

/// The client's `Action_Land` on the shared world (D1290): a fighter
/// landing at one of he01's docking stations has its collisions off, the
/// control exclusion 7 and the throttle 0; with the station's docking
/// camera each physics step runs it into the dock along the launch
/// orientation's third column (turned to face in), faster each second;
/// the landing is due, with the station's base, once its clock reaches
/// 3 s, and ends.
#[test]
fn a_landing_ship_runs_into_the_dock() {
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: nothing lands");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let dock = world
        .load_system_solars(system)
        .into_iter()
        .find(|&h| {
            let base = world
                .get(h)
                .and_then(|o| o.as_equipped())
                .map_or(0, |e| e.docking_point_base);
            let camera = world.get(h).and_then(|o| {
                world
                    .data()
                    .archetypes
                    .solars
                    .get(&o.archetype)
                    .map(|s| s.eq_obj.docking_camera)
            });
            base != 0 && camera == Some(true) && world.launch_pos(h, 0).0
        })
        .expect("a docking station with a docking camera");
    let base = world
        .get(dock)
        .and_then(|o| o.as_equipped())
        .map(|e| e.docking_point_base)
        .expect("its base");
    let (_, at, _) = world.launch_pos(dock, 0);
    let ship = fighter(&mut world, system, Vector::new(at.x + 300.0, at.y, at.z));
    world.land(ship, dock);
    let land = *world.land_state(ship).expect("the landing");
    assert_eq!(land.base_id, base);
    assert!(!land.no_docking_camera);
    assert_eq!(
        world
            .get(ship)
            .and_then(|o| o.as_equipped())
            .map(|e| e.control_exclusion),
        Some(7)
    );
    let start = world.get(ship).expect("ship").engine.position;
    let mut due = None;
    let mut frames = 0;
    while due.is_none() && frames < 200 {
        world.step(system, 1.0 / 30.0);
        due = world.land_update(ship, 1.0 / 30.0);
        frames += 1;
    }
    assert_eq!(due, Some(base), "due with the base");
    assert!((89..=91).contains(&frames), "at 3 s: {frames} frames");
    let end = world.get(ship).expect("ship").engine.position;
    let m = &land.orientation.m;
    let moved = Vector::new(end.x - start.x, end.y - start.y, end.z - start.z);
    let along = -(moved.x * m[0][2] + moved.y * m[1][2] + moved.z * m[2][2]);
    assert!(along > 100.0, "it ran in: {along} m along the way in");
    world.end_land(ship);
    assert!(world.land_state(ship).is_none());
}

/// `IBehaviorManager::get_closest_trailing_ship` (the HUD's trail alert,
/// D2007): a hostile ship behind ours, heading our way and targeting us,
/// counts at its distance; one that does not target us, one ahead of us
/// or one we do not hold hostile does not (`f32::MAX`), and a ship without
/// a manager has no answer.
#[test]
fn the_closest_trailing_ship_is_a_hostile_one_behind_targeting_us() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to fly");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let at = Vector::new(15000.0, 3000.0, -25000.0);
    let spawn = |world: &mut game_sim::object::World, offset: f32, vibe: i32| {
        let mut s = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            Vector::new(at.x, at.y, at.z + offset),
            Matrix::IDENTITY,
        );
        s.vibe = vibe;
        world.spawn_ship(system, &s).expect("he_fighter spawns")
    };
    {
        let (vibes, _) = world.vibes();
        for key in [9001, 9002, 9003] {
            vibes.alloc(key);
        }
    }
    let us = spawn(&mut world, 0.0, 9001);
    assert_eq!(
        world.closest_trailing_ship(us),
        None,
        "no manager, no answer"
    );
    assert!(world.ensure_behavior_manager(us));
    // Ours is hostile toward 9002 and neutral toward 9003.
    {
        let (vibes, rep) = world.vibes();
        let rep = rep.clone();
        assert_eq!(vibes.adjust_attitude(9001, 9002, -1.0, &rep), 0);
    }
    // The identity heading looks down -z, so behind is +z.
    let behind = spawn(&mut world, 300.0, 9002);
    let ahead = spawn(&mut world, -200.0, 9002);
    let friend = spawn(&mut world, 150.0, 9003);
    for _ in 0..3 {
        world.step(system, 1.0 / 30.0);
    }
    assert_eq!(
        world.closest_trailing_ship(us),
        Some(f32::MAX),
        "no one targets us"
    );
    for ship in [behind, ahead, friend] {
        world.command(ship, Command::SetTarget(Some(us), 0));
    }
    let distance = world.closest_trailing_ship(us).expect("a manager");
    assert!(
        (distance - 300.0).abs() < 1.0,
        "the hostile ship behind, not the friend nearer or the one ahead: {distance}"
    );
}

/// `ApplyTurnSensitivity` reaches a ship's behaviour manager
/// (`set_turn_sensitivity`, clamped to 0..0.9 and kept as 1 minus it); a
/// ship without one takes nothing.
#[test]
fn the_turn_sensitivity_option_reaches_the_ships_manager() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to fly");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    assert!(!world.set_turn_sensitivity(ship, 0.5), "no manager yet");
    assert!(world.ensure_behavior_manager(ship));
    // A new manager's factor is the option's 0.25: the client oracle's run
    // fc1 saves that value, so that the port's launch (D1442) leaves the
    // ship at the factor the C++ client's ship keeps (PT340).
    let default = world.behavior_manager(ship).unwrap().state.turn_sensitivity;
    assert_eq!(default, 0.75);
    assert!(world.set_turn_sensitivity(ship, 0.25));
    assert_eq!(
        world
            .behavior_manager(ship)
            .unwrap()
            .state
            .turn_sensitivity
            .to_bits(),
        default.to_bits()
    );
    assert!(world.set_turn_sensitivity(ship, 0.5));
    assert_eq!(
        world.behavior_manager(ship).unwrap().state.turn_sensitivity,
        0.5
    );
    assert!(world.set_turn_sensitivity(ship, 2.0));
    assert_eq!(
        world.behavior_manager(ship).unwrap().state.turn_sensitivity,
        (1.0 - f64::from(0.9f32)) as f32,
        "clamped to 0.9"
    );
}

#[test]
fn a_docking_leaders_target_is_seen_through_its_manager() {
    use game_sim::ai::behavior::{DirectiveOp, DockOp, ids};
    use game_sim::ai::world::AiWorld;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to dock with");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    world.load_system_solars(system);
    let ring_id = create_id(b"he01_Trade_Lane_Ring_30");
    let ring = world.find(ring_id).expect("Ring_30 is loaded");
    let at = world.inspect(ring).unwrap().position;
    let leader = fighter(&mut world, system, Vector::new(at.x + 600.0, at.y, at.z));
    let idle = fighter(&mut world, system, Vector::new(at.x - 600.0, at.y, at.z));
    let graph = world
        .data()
        .state_graphs
        .find(b"FIGHTER", game_sim::ai::state_graph::GraphType::Leader);
    world.submit_state(leader, graph, None);
    world.submit_state(idle, graph, None);
    let dock = DockOp {
        dock_object: ring_id,
        ..DockOp::default()
    };
    assert_eq!(world.submit_directive(leader, &DirectiveOp::Dock(dock)), 1);
    for _ in 0..3 {
        world.step(system, 1.0 / 30.0);
    }
    // The player's docking probe in formation asks the leader's manager
    // (common_behaviormanager.cpp, the single-player branch of index 0xa).
    assert_eq!(
        world.behavior_manager(leader).unwrap().state.behavior,
        ids::DOCK
    );
    assert_eq!(world.manager_dock_target_of(leader), Some(ring_id));
    assert_eq!(world.manager_dock_target_of(idle), None);
}

/// he01 with its solars and a player's fighter that has a manager.
fn he01_with_a_pilot(at: Vector) -> Option<(World, ObjHandle)> {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: nothing to fly to");
        return None;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    world.load_system_solars(system);
    let ship = fighter(&mut world, system, at);
    assert!(world.ensure_behavior_manager(ship));
    Some((world, ship))
}

/// What the manoeuvre bar hears of a behaviour with `target` as the target.
fn asked(
    world: &mut World,
    ship: ObjHandle,
    target: ObjHandle,
    behavior: i32,
) -> game_sim::ai::behavior::EvaluateResult {
    world.command(ship, Command::SetTarget(Some(target), 0));
    world
        .with_behavior_manager(ship, |m, w| m.external_player_evaluate(w, ship, behavior))
        .expect("a manager")
}

/// Turns the shield of a lane ring off or on.
fn ring_shield(world: &mut World, ring: ObjHandle, online: bool) {
    let eq = world.get_mut(ring).and_then(|o| o.equipped.as_deref_mut());
    let eq = eq.expect("a ring's items");
    let slot = eq.equipment.find_first(types::SHIELD).expect("a shield");
    let EquipKind::Shield(s) = &mut eq.equipment.get_mut(slot).unwrap().kind else {
        panic!("no shield");
    };
    s.online = online;
    // Down, it stays down until it is turned on again.
    s.hit_pts = if online { s.max_hit_pts } else { 0.0 };
    s.offline_end_time = if online { 0.0 } else { 1e9 };
}

/// PT219: a planet or moon is docked at through the ring that docks at its
/// base (`FindObjectDockingAtBase`), one without a base not at all.
#[test]
fn a_planet_is_docked_at_through_its_ring() {
    use game_sim::ai::behavior::{DirectiveOp, DockOp, EvaluateResult, ids};
    use game_sim::ai::intercept::find_object_docking_at_base;
    let (system, at) = (create_id(b"he01"), Vector::new(-33267.0, 0.0, -25000.0));
    let Some((mut world, ship)) = he01_with_a_pilot(at) else {
        return;
    };
    for (planet, ring) in [
        (&b"he01_01"[..], &b"Dock_Ring_he01_01"[..]),
        (b"he01_02", b"he01_02_dock_ring"),
    ] {
        let planet_id = create_id(planet);
        let planet = world.find(planet_id).expect("the planet");
        let ring = world.find(create_id(ring)).expect("its ring");
        assert_eq!(find_object_docking_at_base(&world, planet), Some(ring));
        let answer = asked(&mut world, ship, planet, ids::DOCK);
        assert_eq!(answer, EvaluateResult::Blocked);
        let dock = DockOp {
            dock_object: planet_id,
            ..DockOp::default()
        };
        // An order of its own ship: a second one would wait for the first.
        let ship = fighter(&mut world, system, at);
        assert!(world.ensure_behavior_manager(ship));
        assert_eq!(world.submit_directive(ship, &DirectiveOp::Dock(dock)), 1);
        let ring_id = world.get(ring).unwrap().simple.id;
        let m = world.behavior_manager(ship).unwrap();
        let dock = m.behavior(ids::DOCK).unwrap();
        assert_eq!(dock.dock_target(), Some(ring_id));
    }
}

/// PT220: a lane ring with its shield down is out of order for the dock
/// behaviour: it is not offered, and a ship on its way there stops and
/// waits.
#[test]
fn a_ring_with_its_shield_down_takes_no_ship() {
    use game_sim::ai::behavior::{DirectiveOp, DockOp, EvaluateResult, ids};
    let system = create_id(b"he01");
    let Some((mut world, ship)) = he01_with_a_pilot(Vector::ZERO) else {
        return;
    };
    let ring_id = create_id(b"he01_Trade_Lane_Ring_30");
    let ring = world.find(ring_id).expect("Ring_30 is loaded");
    assert_eq!(
        asked(&mut world, ship, ring, ids::DOCK),
        EvaluateResult::Blocked
    );
    ring_shield(&mut world, ring, false);
    assert_eq!(
        asked(&mut world, ship, ring, ids::DOCK),
        EvaluateResult::Skip
    );
    ring_shield(&mut world, ring, true);

    let at = world.inspect(ring).unwrap().position;
    let trader = fighter(&mut world, system, Vector::new(at.x + 3000.0, at.y, at.z));
    let graph = world
        .data()
        .state_graphs
        .find(b"FIGHTER", game_sim::ai::state_graph::GraphType::Leader);
    world.submit_state(trader, graph, None);
    let dock = DockOp {
        dock_object: ring_id,
        ..DockOp::default()
    };
    world.submit_directive(trader, &DirectiveOp::Dock(dock));
    let fly = |world: &mut World, frames: usize| {
        for _ in 0..frames {
            world.step(system, 1.0 / 30.0);
        }
        let ship = world.inspect(trader).unwrap();
        let v = ship.velocity;
        (ship.position.x - at.x, v.x.hypot(v.y).hypot(v.z))
    };
    // It comes near the ring first (`GotoBehavior` flies that part).
    ring_shield(&mut world, ring, false);
    let (left, speed) = fly(&mut world, 700);
    assert!(
        (800.0..1000.0).contains(&left) && speed < 0.1,
        "{left} {speed}"
    );
    ring_shield(&mut world, ring, true);
    let (near, speed) = fly(&mut world, 100);
    assert!(near < left - 200.0 && speed > 70.0, "{near} {speed}");
}

/// PT223, PT224: in a trade lane neither a Go To nor a formation is offered;
/// a charging cruise engine is no lane.
#[test]
fn a_ship_in_a_lane_is_offered_no_go_to_and_no_formation() {
    use game_sim::ai::behavior::{EvaluateResult, ids};
    let system = create_id(b"he01");
    let Some((mut world, ship)) = he01_with_a_pilot(Vector::new(15000.0, 3000.0, -25000.0)) else {
        return;
    };
    let ring = world.find(create_id(b"he01_Trade_Lane_Ring_30")).unwrap();
    let friend = fighter(&mut world, system, Vector::new(15300.0, 3000.0, -25000.0));
    let both = |world: &mut World| {
        (
            asked(world, ship, ring, ids::GOTO),
            asked(world, ship, friend, ids::FORMATION),
        )
    };
    let offered = (EvaluateResult::Blocked, EvaluateResult::Blocked);
    assert_eq!(both(&mut world), offered);
    let eq = world.get_mut(ship).and_then(|o| o.equipped.as_deref_mut());
    let eq = &mut eq.unwrap().equipment;
    let slot = eq.find_first(types::ENGINE).expect("an engine");
    let EquipKind::Engine(engine) = &mut eq.get_mut(slot).unwrap().kind else {
        panic!("no engine");
    };
    engine.cruise_active = true;
    let view = world.ai_view(ship).unwrap();
    assert_eq!(view.cruise, Some((true, true)), "it charges");
    assert_eq!(both(&mut world), offered);
    world.use_tradelane(ship, true);
    assert_eq!(
        both(&mut world),
        (EvaluateResult::Skip, EvaluateResult::Skip)
    );
}

/// A station's bay door is a free part whose golem the dock animation moves
/// (`CEqObj::update_docking_animations`' `EvalPlayback` and `AnimDB::Add`,
/// D182): opening he01_08's (largestation1) first berth slides the
/// `dock1_door_lod1` body out of the bay, and closing it brings the body
/// back. Its contact shape goes with it, so a ship leaving the bay does not
/// meet a closed door (o1b's pirate wave).
#[test]
fn a_bay_door_moves_with_its_dock_animation() {
    use game_sim::object::world::ActivateResult;
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no bay doors");
        return;
    };
    let system = create_id(b"he01");
    let station = create_id(b"he01_08");
    let made = world.load_system_solars_where(system, |s| s.nickname == station);
    let h = *made.first().expect("he01_08 spawns");
    world.set_always_update(h, true);
    let door = neuron_core::hash::name_crc32(b"dock1_door_lod1");
    let index = world
        .get(h)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| {
            eq.docking_points
                .iter()
                .position(|p| p.anim.eq_ignore_ascii_case(b"Sc_open dock1"))
        })
        .expect("the first berth");
    let body = world
        .get(h)
        .and_then(|o| {
            o.physical
                .free_parts
                .iter()
                .find(|p| p.part_map.first().is_some_and(|e| e.part_id == door))
                .map(|p| p.body)
        })
        .expect("the door is a free part");
    let at = |w: &game_sim::object::World| {
        w.physics(system)
            .and_then(|p| p.transform(body))
            .map(|(pos, _)| pos)
            .expect("the door's body")
    };
    let dt = 1.0 / 30.0;
    for _ in 0..5 {
        world.step(system, dt);
    }
    let closed = at(&world);
    assert_eq!(
        world.activate_docking_point(h, true, index),
        ActivateResult::Changed
    );
    for _ in 0..300 {
        world.step(system, dt);
    }
    let open = at(&world);
    let moved = |a: Vector, b: Vector| {
        let d = [
            f64::from(a.x) - f64::from(b.x),
            f64::from(a.y) - f64::from(b.y),
            f64::from(a.z) - f64::from(b.z),
        ];
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    };
    println!("door closed at {closed:?}, open at {open:?}");
    assert!(moved(closed, open) > 1.0, "the door slides open");
    assert_eq!(
        world.activate_docking_point(h, false, index),
        ActivateResult::Changed
    );
    for _ in 0..300 {
        world.step(system, dt);
    }
    assert!(moved(closed, at(&world)) < 0.01, "and back");
}

/// A gate of `archetype` at the origin of an empty he01 in a single-player
/// world, kept updated, with a ship at `ship`.
fn gate_with_ship(
    archetype: &[u8],
    ship: Vector,
) -> Option<(
    game_sim::object::World,
    game_sim::object::ObjHandle,
    game_sim::object::ObjHandle,
)> {
    use game_sim::object::world::SolarSpawn;
    let mut world = support::world::world(WorldConfig {
        single_player: true,
        step_mode: StepMode::SinglePlayer,
        ..WorldConfig::default()
    })?;
    let system = create_id(b"he01");
    world.load_system_solars_where(system, |_| false);
    let spawn = SolarSpawn {
        archetype: create_id(archetype),
        nickname: create_id(b"test_gate"),
        position: Vector::ZERO,
        orientation: Matrix::IDENTITY,
        dest_system: create_id(b"he02"),
        ..SolarSpawn::default()
    };
    let gate = world.spawn_solar(system, &spawn).expect("the gate spawns");
    world.set_always_update(gate, true);
    let ship = fighter(&mut world, system, ship);
    Some((world, gate, ship))
}

/// `frames` frames of single player, whose client runs the animations.
fn play(world: &mut game_sim::object::World, frames: usize) {
    for _ in 0..frames {
        world.step(create_id(b"he01"), 1.0 / 30.0);
        world.update_anim(1.0 / 30.0);
    }
}

/// The gate's free parts' poses.
fn leaves(world: &game_sim::object::World, gate: game_sim::object::ObjHandle) -> Vec<Matrix> {
    let physics = world.physics(create_id(b"he01")).expect("he01's physics");
    let parts = &world.get(gate).expect("the gate").physical.free_parts;
    parts
        .iter()
        .map(|p| physics.transform(p.body).expect("the leaf's body").1)
        .collect()
}

/// The largest angle between two poses of a leaf.
fn turned(a: &[Matrix], b: &[Matrix]) -> f64 {
    let angle = |(a, b): (&Matrix, &Matrix)| {
        let mut trace = 0.0;
        for (x, y) in a.m.iter().flatten().zip(b.m.iter().flatten()) {
            trace += f64::from(*x) * f64::from(*y);
        }
        ((trace - 1.0) / 2.0).clamp(-1.0, 1.0).acos()
    };
    a.iter().zip(b).map(angle).fold(0.0, f64::max)
}

/// PT105: a gate's opening animation moves its leaves, bodies and all
/// (`CSolar::update_system_gate`'s `EvalPlayback` and `AnimDB::Add`). The
/// Dyson sphere's hatch turns its ten leaves out of the way and back; a
/// ship among them is pushed aside.
#[test]
fn a_gates_leaves_open_and_close() {
    // The leaves of the hatch swing down through the ship's place.
    let among = Vector::new(0.0, -14.0, 64.0);
    for (archetype, count) in [(&b"dyson_airlock"[..], 10), (b"jumpgate", 5)] {
        let name = String::from_utf8_lossy(archetype).into_owned();
        let Some((mut world, gate, ship)) = gate_with_ship(archetype, among) else {
            println!("outdir/ is missing: no gates");
            return;
        };
        play(&mut world, 1);
        let closed = leaves(&world, gate);
        assert_eq!(closed.len(), count, "{name}");
        assert_eq!(world.activate_gate(gate, true), Some(true));
        play(&mut world, 200);
        let open = turned(&closed, &leaves(&world, gate));
        let at = world.get(ship).expect("the ship").engine.position;
        println!("{name}: turned {open}, the ship at {at:?}");
        assert!(open > 0.5, "{name} opens");
        if archetype == b"dyson_airlock" {
            let away = (at.y - among.y).hypot(at.z - among.z);
            assert!((20.0..200.0).contains(&away), "pushed aside by {away}");
        }
        // It closes 5 s after it is told to.
        assert_eq!(world.activate_gate(gate, false), Some(true));
        play(&mut world, 500);
        let back = turned(&closed, &leaves(&world, gate));
        println!("{name}: closed again {back}");
        assert!(back < 0.01, "{name} closes");
    }
}

/// The playbacks of a system's gates, stations and rings go with their
/// objects (`CEqObj::flush_animations`, `~CSolar`), whether they ever moved
/// or not: he01 leaves none behind, loaded and unloaded twice.
#[test]
fn a_systems_playbacks_go_with_it() {
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        step_mode: StepMode::SinglePlayer,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: no gates");
        return;
    };
    let system = create_id(b"he01");
    for round in 0..2 {
        let solars = world.load_system_solars_where(system, |_| true);
        let loaded = world.playback_count();
        // One gate opens; the others never do.
        let mut gates = solars.into_iter().filter(|&h| {
            let archetype = world.get(h).map(|o| o.archetype);
            archetype == Some(create_id(b"jumpgate"))
        });
        let gate = gates.next().expect("a gate");
        world.set_always_update(gate, true);
        assert_eq!(world.activate_gate(gate, true), Some(true));
        play(&mut world, 30);
        world.unload_system(system);
        println!("round {round}: {loaded}, then {}", world.playback_count());
        assert!(loaded > 5, "he01 has gates and docks: {loaded}");
        assert_eq!(world.playback_count(), 0);
    }
}

/// The gates without an opening animation answer as before and have nothing
/// to move.
#[test]
fn a_gate_without_leaves_only_tells() {
    let Some((mut world, gate, _)) =
        gate_with_ship(b"veilborn_gate", Vector::new(0.0, 5000.0, 0.0))
    else {
        println!("outdir/ is missing: no gates");
        return;
    };
    assert!(leaves(&world, gate).is_empty());
    assert_eq!(world.activate_gate(gate, true), Some(true));
    let mut codes = Vec::new();
    for tick in 0..800 {
        if tick == 400 {
            assert_eq!(world.activate_gate(gate, false), Some(true));
        }
        play(&mut world, 1);
        for event in world.take_events() {
            if let WorldEvent::Gate { code, .. } = event {
                codes.push(code);
            }
        }
    }
    assert_eq!(codes, [0, 1, 2, 3]);
}

/// A single-player world's instances carry their meshes' spheres
/// (`MeshSpheres::client`), and a part the shatter cuts off keeps its own
/// as its extent, as the reference's `GetInstanceExtent` reads the render
/// component's: the `.sur` box stands in only without one (D1411).
#[test]
fn a_shatter_piece_keeps_its_mesh_sphere() {
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        server_physics: false,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: nothing to shatter");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let ship = fighter(&mut world, system, Vector::new(15000.0, 3000.0, -25000.0));
    // Each part instance's own extent before the shatter, by name.
    let root = world
        .get(ship)
        .and_then(|o| o.engine.instance)
        .expect("root");
    let scene = world.scene();
    let mut own = Vec::new();
    let mut child = scene.related_instance(Some(root), 1, None);
    while let Some(c) = child {
        let name = scene.instance_name(Some(c)).0.map(<[u8]>::to_vec);
        own.push((name, scene.instance_own_extent(Some(c))));
        child = scene.related_instance(Some(root), 1, Some(c));
    }
    assert!(
        own.iter().any(|(_, e)| e.is_some_and(|(r, _)| r > 0.0)),
        "the parts have mesh spheres: {own:?}"
    );
    let pieces = world.collect_shatter_pieces(ship, 20);
    let mut kept = 0;
    for p in pieces {
        let instance = world.get(p).and_then(|o| o.engine.instance);
        let name = world.scene().instance_name(instance).0.map(<[u8]>::to_vec);
        // A name more than one instance carries (an attached item's
        // `Root`) is a split piece's, not a part's.
        if name.is_none() || own.iter().filter(|(n, _)| *n == name).count() != 1 {
            continue;
        }
        let Some((_, Some((mesh, _)))) = own.iter().find(|(n, _)| *n == name) else {
            continue;
        };
        if *mesh > 0.0 {
            let piece = world.scene().instance_own_extent(instance).map(|(r, _)| r);
            assert_eq!(piece, Some(*mesh), "{name:?}");
            kept += 1;
        }
    }
    assert!(kept > 0, "a piece kept its mesh sphere");
}

/// PT48: an explosion's innards debris (`CreateDebrisGameobjFromArch`, a
/// `[Simple]` archetype's model as a plain object) gets its body from the
/// model's surface, as the reference's does, not the physics default part
/// (`PhyArch::GetDefaultPart`, radius 0.75), which the port took when the
/// object's archetype was looked up among the equipment only.
#[test]
fn an_innards_debris_object_takes_its_models_surface() {
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: no debris");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    for name in [
        b"simple_space_module_dmgC".as_slice(),
        b"simple_space_module_dmgD",
        b"simple_space_module_dmgE",
    ] {
        let h = world
            .create_simple_object(system, create_id(name), Vector::new(0.0, 0.0, 0.0))
            .expect("the simple's object");
        assert!(world.get(h).unwrap().physical.body.is_some());
        let (radius, _) = world.physical_radius_r(h);
        assert_ne!(
            radius,
            0.75,
            "{}: the default part",
            String::from_utf8_lossy(name)
        );
        assert!(radius > 1.0, "{}: {radius}", String::from_utf8_lossy(name));
    }
}

/// PT48: `StarSystem::explode`'s impulse pass pushes only a `CSimple`
/// root (`(ObjectClass & 3) == 3`). ng1's domes light `freeport7_dome_fuse2`,
/// whose `[impulse]` (40000 at `HpDome`) the port's server set off on the
/// dome's separated groups, plain objects of mass 10, flinging them to the
/// 990 speed cap where the C++'s keep their 170 from `child_impulse`.
#[test]
fn a_blasts_impulse_skips_a_plain_object() {
    use game_sim::object::damage::{Blast, CAUSE_GUN};
    use game_sim::object::world::SolarSpawn;
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: nothing to push");
        return;
    };
    let system = create_id(b"RELAYSEVEN_system");
    world.load_system(system);
    let at = Vector::new(4118.0, 1000.0, -21000.0);
    let dome = world
        .spawn_solar(
            system,
            &SolarSpawn {
                archetype: create_id(b"freeport7_space_dome"),
                nickname: create_id(b"pt48_dome"),
                position: at,
                destructible: true,
                hit_pts: -1.0,
                ..SolarSpawn::default()
            },
        )
        .expect("the dome");
    let piece = world.collect_shatter_pieces(dome, 1)[0];
    let group = world.collision_group(dome);
    world.build_piece_sphere(piece, &group);
    assert!(world.body(piece).is_some(), "the piece has a body");
    let ship = fighter(&mut world, system, Vector::new(4118.0, 1000.0, -20800.0));
    let centre = world.get(piece).unwrap().engine.position;
    let blast = Blast {
        position: Vector::new(centre.x, centre.y - 10.0, centre.z),
        radius: 1000.0,
        hull_damage: 0.0,
        energy_damage: 0.0,
    };
    world.explode_caused(system, &blast, CAUSE_GUN, 0, None, 40000.0);
    world.step(system, 1.0 / 30.0);
    let speed = |v: Vector| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    assert!(
        speed(world.velocity(piece)) < 1.0,
        "the piece is not pushed"
    );
    assert!(speed(world.velocity(ship)) > 1.0, "the ship is");
}

/// `PhySys_SplitInstance` ends with `PhySys_LinkAllDirectChildren(New,
/// New)`: an object under the split instance that is not the piece's (a
/// damage cap an earlier group's destruction attached on one of its
/// hardpoints) joins the piece's core, and the piece takes that core's
/// limit with it (PT48: o1's ship 25, whose wreck is 150.82 across in the
/// C++). The groups of an rh_cruiser are separated one by one; after each
/// split every other object under the piece shares its core.
#[test]
fn a_split_piece_takes_the_objects_under_it_into_its_core() {
    use game_sim::equip::Fate;
    use game_sim::object::damage::{DamageEntry, DamageList};
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: no cruiser");
        return;
    };
    let system = create_id(b"li01");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"rh_cruiser"),
        create_id(b"MSN01a_Donau"),
        Vector::new(-35000.0, 0.0, -26600.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("rh_cruiser spawns");
    let mut linked = 0;
    // From the last group down, so the hull's caps (each destroyed
    // group's parent damage objects) are on before group 4 splits off.
    for group in (1..=24u16).rev() {
        let list = DamageList {
            entries: vec![DamageEntry {
                sub_obj_id: group,
                hit_pts: 0.0,
                fate: Fate::Separated,
            }],
            ..DamageList::default()
        };
        world.apply_damage_list(ship, &list);
        let (separations, _) = world.client_destroy_groups(ship, &list);
        for s in separations {
            let piece = world.get(s.piece).expect("the piece");
            let root = piece.engine.instance;
            let (psys, pbody) = world.body(s.piece).expect("the piece's body");
            let physics = world.physics(psys).expect("its physics");
            let core = physics.core(pbody).expect("its core");
            if group == 4 {
                // The hull's core (with its three caps, 88.7) and the
                // distance to it: the C++'s wreck is 150.822 in o1.
                assert!(
                    (150.0..151.5).contains(&core.upper_limit_radius),
                    "{}",
                    core.upper_limit_radius
                );
            }
            let mut stack: Vec<_> = root.into_iter().collect();
            while let Some(i) = stack.pop() {
                let mut cursor = None;
                while let Some(c) = world.scene().related_instance(Some(i), 1, cursor) {
                    cursor = Some(c);
                    stack.push(c);
                    let Some(other) = world.object_of_instance(c) else {
                        continue;
                    };
                    if other == s.piece {
                        continue;
                    }
                    let Some((_, body)) = world.body(other) else {
                        continue;
                    };
                    let shares = physics.core(body).is_some_and(|c| std::ptr::eq(c, core));
                    assert!(
                        shares,
                        "group {group}: {other:?} under the piece keeps its core"
                    );
                    linked += 1;
                }
            }
        }
    }
    assert!(linked > 0, "no group's piece held another object");
}

/// A collision group's sphere is that of its own parts
/// (`CArchGroup::GetBoundingSphere`), and a part belongs to the nearest
/// group above it (`CArchGroupManager::InstToSubObjID`). The server's parts
/// have no sphere of their own (no VMesh plugin), so a group of one part has
/// radius 0 at that part: the two turrets on the Dornmark cruiser's tower do
/// not count, though its instance tree with them is 20 m wide (o1 f12623:
/// they put the tower in reach of blasts that miss it).
#[test]
fn a_collision_group_is_measured_and_found_by_its_own_parts() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no groups to measure");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let mut ship = |name: &[u8]| {
        let at = Vector::new(0.0, 9000.0, 0.0);
        let spawn = ShipSpawn::new(create_id(name), create_id(name), at, Matrix::IDENTITY);
        let h = world.spawn_ship(system, &spawn).expect("the ship spawns");
        let eq = world.get(h).and_then(|o| o.as_equipped()).expect("a ship");
        (h, eq.arch_groups.clone())
    };
    let (cruiser, cruiser_groups) = ship(b"rh_cruiser");
    let (battleship, battleship_groups) = ship(b"ku_battleship");

    let tower = cruiser_groups.iter().find(|g| g.id == 8).expect("group 8");
    assert_eq!(tower.name, b"Rh_port_tower_lod1");
    let root = tower.root_instance.expect("its part");
    let (radius, center) = world
        .group_bounding_sphere(cruiser, 8)
        .expect("a live group");
    assert_eq!(radius, 0.0, "without its turrets");
    let part = world.scene().instance_transform(Some(root)).translation;
    let off = [center.x - part.x, center.y - part.y, center.z - part.z];
    assert!(off.iter().all(|d| d.abs() < 0.01), "{center:?} at {part:?}");
    assert_eq!(world.sub_obj_center_of_mass(cruiser, 8), Some(center));

    // The battleship's engine group has two more parts of its own and four
    // groups below it.
    let engine = battleship_groups
        .iter()
        .find(|g| g.id == 8)
        .expect("group 8");
    let ids: Vec<_> = engine
        .instances
        .iter()
        .map(|&i| world.inst_to_sub_obj_id(battleship, Some(i)))
        .collect();
    assert_eq!(ids, [8, 9, 10, 8, 13, 14, 8]);
    let (radius, _) = world
        .group_bounding_sphere(battleship, 8)
        .expect("a live group");
    assert!((radius - 39.23).abs() < 0.01, "its three parts: {radius}");
}

/// PT229: a jump gate's moving arm is a body of its own, and what hits it
/// has hit the gate (`GetRoot` in `ResolveCollisionSide`): a shot and a
/// ship.
#[test]
fn a_gates_moving_arm_belongs_to_the_gate() {
    use game_sim::object::world::ProjectileSpawn;
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        step_mode: StepMode::SinglePlayer,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: no gate");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    world.load_system_solars(system);
    let gate = world.find(create_id(b"he01_to_he02")).expect("the gate");
    let c = world.inspect(gate).unwrap().position;
    // A way in that meets an arm first.
    let along = |from: Vector, to: Vector, t: f32| {
        Vector::new(
            from.x + (to.x - from.x) * t,
            from.y + (to.y - from.y) * t,
            from.z + (to.z - from.z) * t,
        )
    };
    let physics = world.physics(system).unwrap();
    let (from, hit) = (0..360u16)
        .find_map(|i| {
            let (sin, cos) = (f32::from(i) * 0.7).sin_cos();
            let from = Vector::new(
                c.x + 900.0 * cos,
                c.y + 900.0 * sin,
                c.z + f32::from(i % 60) * 10.0,
            );
            let first = *physics.find_ray_collisions(from, c, 1).first()?;
            let (owner, _) = world.free_part(first.user_key)?;
            assert_eq!(owner, gate);
            Some((from, first))
        })
        .expect("an arm in the way");
    let length = {
        let d = Vector::new(from.x - c.x, from.y - c.y, from.z - c.z);
        d.x.hypot(d.y).hypot(d.z)
    };
    let back = |m: f32| along(hit.point, from, m / hit.distance.max(1.0));
    let speed = |v: f32| {
        Vector::new(
            (c.x - from.x) / length * v,
            (c.y - from.y) / length * v,
            (c.z - from.z) / length * v,
        )
    };
    let shot = ProjectileSpawn {
        archetype: create_id(b"li_gun01_mark01_ammo"),
        owner: 0,
        position: back(12.0),
        orientation: Matrix::IDENTITY,
        velocity: speed(600.0),
        target: None,
        angular_velocity: Vector::ZERO,
    };
    world.create_bullet(system, &shot).expect("a bullet");
    let mut spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        back(30.0),
        Matrix::IDENTITY,
    );
    spawn.velocity = speed(200.0);
    let ship = world.spawn_ship(system, &spawn).expect("a ship");
    let id = |h: ObjHandle| world.get(h).unwrap().simple.id;
    let (gate, ship) = (id(gate), id(ship));
    let (mut shots, mut crashes) = (Vec::new(), 0);
    for frame in 0..30 {
        world.step(system, 1.0 / 30.0);
        for event in world.take_events() {
            match event {
                WorldEvent::MunitionHit { target, .. } if target == gate => shots.push(frame),
                WorldEvent::Collision { a, b, damage, .. } if (a, b) == (gate, ship) => {
                    crashes += 1;
                    assert!(damage > 0.0);
                }
                _ => {}
            }
        }
    }
    // At the arm, not behind it.
    assert_eq!(shots, [0]);
    assert!(crashes > 0);
}

/// `CSolar::init` switches the weapons of a system's own solars off outside
/// single player, which also keeps them from being destroyed; a mission's
/// solar (`bDynamic`) stays as in single player.
#[test]
fn a_missions_platform_can_be_destroyed_on_a_server() {
    use game_sim::object::damage::DamageList;
    use game_sim::object::world::SolarSpawn;
    let system = create_id(b"he01");
    let survives = |single_player, dynamic| {
        let mut world = support::world::world(WorldConfig {
            single_player,
            ..WorldConfig::default()
        })?;
        world.load_system(system);
        let spawn = SolarSpawn {
            archetype: create_id(b"wplatform"),
            nickname: create_id(b"test_platform"),
            position: Vector::new(15000.0, 3000.0, -25000.0),
            destructible: true,
            dynamic,
            ..SolarSpawn::default()
        };
        let platform = world.spawn_solar(system, &spawn).expect("it spawns");
        world.apply_damage_list(
            platform,
            &DamageList {
                destroyed: true,
                ..DamageList::default()
            },
        );
        Some(world.get(platform).is_some_and(|o| !o.dead))
    };
    let Some(alone) = survives(true, false) else {
        println!("outdir/ is missing: no platform");
        return;
    };
    assert!(!alone, "single player");
    assert_eq!(survives(true, true), Some(false), "single player's mission");
    assert_eq!(survives(false, false), Some(true), "a server's own");
    assert_eq!(survives(false, true), Some(false), "a server's mission");
}

/// `CSolar::cache_physical_props`: the physical radius of a solar covers
/// its free parts, a gate's doors above all. A station whose hull covers
/// its parts has its core's. Outside single player the cores turn about
/// the models' origins, and the radii are measured from there.
#[test]
fn a_gates_radius_covers_its_doors() {
    use game_sim::object::world::SolarSpawn;
    let system = create_id(b"he01");
    let radii = |single_player, archetype: &[u8]| {
        let mut world = support::world::world(WorldConfig {
            single_player,
            ..WorldConfig::default()
        })?;
        world.load_system(system);
        let spawn = SolarSpawn {
            archetype: create_id(archetype),
            nickname: create_id(b"test_solar"),
            position: Vector::new(15000.0, 3000.0, -25000.0),
            ..SolarSpawn::default()
        };
        let h = world.spawn_solar(system, &spawn).expect("it spawns");
        let body = world.get(h).unwrap().physical.body.unwrap();
        let core = world.physics(system).unwrap().core(body).unwrap();
        Some((core.upper_limit_radius, world.physical_radius_r(h).0))
    };
    let near = |got: Option<(f32, f32)>, core: f32, radius: f32| {
        let got = got.expect("the data");
        assert!(
            (got.0 - core).abs() < 0.1 && (got.1 - radius).abs() < 0.1,
            "{got:?}"
        );
    };
    let gate = radii(true, b"jumpgate");
    if gate.is_none() {
        println!("outdir/ is missing: no gate");
        return;
    }
    near(gate, 469.67, 627.34);
    near(radii(false, b"jumpgate"), 511.85, 798.03);
    near(radii(true, b"dyson_airlock"), 209.41, 225.42);
    let (core, station) = radii(true, b"space_factory01").unwrap();
    assert_eq!(station.to_bits(), core.to_bits());
}

/// `CShip::VerifyTarget`: a chosen part is dropped once it is destroyed,
/// also a part that does not come off the ship (`ge_fighter2`'s middle wing
/// has no `separable`).
#[test]
fn a_destroyed_part_is_no_sub_target() {
    use game_sim::equip::Fate;
    use game_sim::object::damage::{DamageEntry, DamageList};
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no ship");
        return;
    };
    let system = create_id(b"he01");
    world.load_system(system);
    let at = Vector::new(15000.0, 3000.0, -25000.0);
    let hunter = fighter(&mut world, system, at);
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter2"),
        0,
        Vector::new(at.x, at.y, at.z - 300.0),
        Matrix::IDENTITY,
    );
    let prey = world.spawn_ship(system, &spawn).expect("it spawns");
    let groups = &world.get(prey).unwrap().as_equipped().unwrap().arch_groups;
    let wing = groups
        .iter()
        .find(|g| !g.separable && g.root_instance.is_some());
    let wing = wing.expect("the part that stays").id;
    let chosen = |world: &mut World| {
        world.verify_target(hunter);
        world.get(hunter).unwrap().as_ship().unwrap().sub_target
    };
    world.command(hunter, Command::SetTarget(Some(prey), wing));
    assert_eq!(chosen(&mut world), wing);
    let entries = vec![DamageEntry {
        sub_obj_id: wing,
        hit_pts: 0.0,
        fate: Fate::Separated,
    }];
    world.apply_damage_list(
        prey,
        &DamageList {
            entries,
            ..DamageList::default()
        },
    );
    assert_ne!(chosen(&mut world), wing);
}

/// `CSimple::update_zones` on a multiplayer server: a player's ship under
/// remote correction is in the zone its client last reported it in, not in
/// the one the server's body is in, and in none before the first report
/// (PT254). Any other ship is where its body is.
#[test]
fn a_players_ship_is_in_the_zone_its_client_reported() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        println!("outdir/ is missing: no zones");
        return;
    };
    let system = create_id(b"ve04");
    world.load_system(system);
    let zone = create_id(b"Zone_ve04_LD14_radioactive");
    let inside = Vector::new(-38713.0, 0.0, -67918.0);
    let outside = Vector::new(inside.x, 60000.0, inside.z);
    let ship = fighter(&mut world, system, inside);
    let zone_of = |world: &mut game_sim::object::World| {
        world.update_object(ship, 0.0, 0);
        let s = &world.get(ship).unwrap().simple;
        (s.zone, s.zone_immersion)
    };
    let (own, immersion) = zone_of(&mut world);
    assert_eq!(own, Some(zone));
    assert!(immersion > 0.0);

    let turn = neuron_core::math::Quaternion::IDENTITY;
    world.rc_begin(ship, inside, Vector::ZERO, turn, Vector::ZERO);
    assert_eq!(zone_of(&mut world).0, Some(zone), "no player's");
    world.get_mut(ship).unwrap().simple.owner_player = 1;
    // Nothing reported yet: no zone, the immersion as it was.
    assert_eq!(zone_of(&mut world), (None, immersion));
    assert_eq!(world.get(ship).unwrap().simple.scanner_interference(), 0.0);
    world.rc_set(ship, outside, turn, 0.5);
    assert_eq!(zone_of(&mut world), (None, 0.0), "the client is outside");
    world.rc_set(ship, inside, turn, 1.0);
    let o = world.get_mut(ship).unwrap();
    o.engine.position = outside;
    assert_eq!(zone_of(&mut world), (Some(zone), immersion));
    // Without the remote correction the body's place counts.
    world.rc_end(ship);
    world.get_mut(ship).unwrap().engine.position = outside;
    assert_eq!(zone_of(&mut world), (None, 0.0));
}

/// PT314: a collision group is on the part its name gives in the object's
/// whole instance tree (`FindChild`, `common_hierarchy.cpp:277`), the parts
/// of a solar that hang free among them, which are in no part map of its
/// own. Every solar and every ship of the data is made once.
#[test]
fn every_collision_group_finds_the_part_it_names() {
    use game_sim::object::world::SolarSpawn;
    let Some(data) = support::world::game_data() else {
        println!("outdir/ is missing: no groups");
        return;
    };
    let mut world = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    })
    .expect("a world");
    let system = create_id(b"he01");
    world.load_system_solars_where(system, |_| false);
    let at = Vector::new(0.0, 0.0, -90_000.0);
    let solars = data.archetypes.solars.keys().map(|&id| (id, true));
    let ships = data.archetypes.ships.keys().map(|&id| (id, false));
    let (mut found, mut free) = (0, 0);
    for (archetype, solar) in solars.chain(ships).collect::<Vec<_>>() {
        let made = if solar {
            let spawn = SolarSpawn {
                archetype,
                nickname: create_id(b"pt314"),
                position: at,
                ..SolarSpawn::default()
            };
            world.spawn_solar(system, &spawn)
        } else {
            world.spawn_ship(system, &ShipSpawn::new(archetype, 0, at, Matrix::IDENTITY))
        };
        let Ok(h) = made else { continue };
        let object = world.get(h).expect("the object");
        let scene = world.scene();
        let mut below = Vec::new();
        let mut stack: Vec<_> = object.engine.instance.into_iter().collect();
        while let Some(i) = stack.pop() {
            let mut cursor = None;
            while let Some(c) = scene.related_instance(Some(i), 1, cursor) {
                cursor = Some(c);
                stack.push(c);
                below.push((scene.instance_name(Some(c)).0.map(<[u8]>::to_vec), c));
            }
        }
        for g in &object.as_equipped().expect("equipped").arch_groups {
            let named = |(name, _): &&(Option<Vec<u8>>, _)| {
                let name = name.as_deref().unwrap_or_default();
                name.eq_ignore_ascii_case(&g.name)
            };
            let part = below.iter().find(named).map(|(_, i)| *i);
            let name = String::from_utf8_lossy(&g.name);
            assert_eq!(g.root_instance, part, "{archetype:x}: {name}");
            found += usize::from(part.is_some());
            let parts = &object.physical.free_parts;
            let hangs = |p: &game_sim::object::FreePart| {
                let mut map = p.part_map.iter();
                part.is_some() && map.any(|e| e.instance == part)
            };
            free += usize::from(parts.iter().any(hangs));
        }
        world.destroy(h, 0);
    }
    println!("{found} groups on their parts, {free} of them free");
    assert!(found > 400 && free == 5, "{found}, {free}");
}

/// PT314: the disc of Mission 11's satellite (`gas_collector`) hangs free.
/// As the dying satellite's fuse destroys the disc's group (fate `debris`),
/// the disc leaves the satellite as a piece with the body it had, off its
/// golem (`PhySys::Detach`, `common_physys_build.cpp:680`): the group's
/// child impulse only lets it drift, for the body keeps its 100000 of mass
/// (`GOLEM_CHILD_MASS`) and does not take the group's 20. With a loot fate
/// the disc goes in place.
#[test]
fn the_gas_collectors_disc_breaks_off() {
    use game_sim::equip::Fate;
    use game_sim::object::damage::{DamageEntry, DamageList};
    use game_sim::object::world::SolarSpawn;
    let Some(mut world) = support::world::world(WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    }) else {
        println!("outdir/ is missing: no gas collector");
        return;
    };
    let system = create_id(b"he01");
    world.load_system_solars_where(system, |_| false);
    let mut collector = |x: f32| {
        let spawn = SolarSpawn {
            archetype: create_id(b"gas_collector"),
            nickname: create_id(b"satellite"),
            position: Vector::new(x, 0.0, 0.0),
            destructible: true,
            hit_pts: -1.0,
            ..SolarSpawn::default()
        };
        let h = world.spawn_solar(system, &spawn).expect("the collector");
        world.set_always_update(h, true);
        let groups = &world.get(h).unwrap().as_equipped().unwrap().arch_groups;
        let disc = groups.iter().find(|g| g.name == b"disc_lod1").unwrap();
        (h, disc.id, disc.root_instance.expect("the disc"))
    };
    let made = [collector(0.0), collector(20_000.0)];
    for ((h, group, disc), fate) in made.into_iter().zip([Fate::Separated, Fate::Loot]) {
        assert_eq!(
            world.inst_to_sub_obj_id(h, Some(disc)),
            group,
            "a hit on it"
        );
        let free = |w: &game_sim::object::World| w.get(h).unwrap().physical.free_parts.clone();
        let before = free(&world);
        let list = DamageList {
            entries: vec![DamageEntry {
                sub_obj_id: group,
                hit_pts: 0.0,
                fate,
            }],
            ..DamageList::default()
        };
        world.apply_damage_list(h, &list);
        let (separations, _) = world.client_destroy_groups(h, &list);
        let after = free(&world);
        assert_eq!(after.len(), before.len() - 1);
        let gone = before.iter().find(|p| !after.contains(p)).unwrap();
        if fate == Fate::Loot {
            assert!(separations.is_empty());
            assert!(world.physics(system).unwrap().core(gone.body).is_none());
            assert_eq!(world.scene().instance_parent(Some(disc)), None);
            continue;
        }
        let piece = separations[0].piece;
        assert_eq!(world.body(piece), Some((system, gone.body)), "its own body");
        assert_eq!(world.get(piece).unwrap().engine.instance, Some(disc));
        assert_eq!(world.scene().instance_parent(Some(disc)), None);
        world.step(system, 1.0 / 30.0);
        let speed = world.velocity(piece);
        let speed = (speed.x * speed.x + speed.y * speed.y + speed.z * speed.z).sqrt();
        assert!((0.18..=0.2).contains(&speed), "20000 on 100000: {speed}");
        // Off the golem it does not come back.
        let place = |w: &game_sim::object::World| w.get(piece).unwrap().engine.position;
        let start = place(&world);
        let mut before = 0.0;
        for _ in 0..3 {
            for _ in 0..30 {
                world.step(system, 1.0 / 30.0);
            }
            let to = place(&world);
            let d = [to.x - start.x, to.y - start.y, to.z - start.z];
            let moved = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            assert!(moved > before + 0.01, "{moved} after {before}");
            before = moved;
        }
    }
}
