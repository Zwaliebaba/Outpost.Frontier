//! PT247, held back until the owner has answered: a probe, not a finished
//! test. In fr02's minefield it takes a mine in a cube that is empty for a
//! player (`empty_cube_frequency` 0.2) and that a dedicated server fills,
//! puts a player's ship 60 m from it and prints what the mine does. It asserts
//! nothing about the fault.
mod support;
use game_sim::object::KindData;
use game_sim::object::world::{ShipSpawn, WorldConfig};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};

#[test]
#[ignore = "a probe that prints; PT247 waits for the owner"]
fn a_mine_no_player_sees() {
    let Some(mut world) = support::world::world(WorldConfig::default()) else {
        return;
    };
    assert!(!world.config().single_player);
    let system = create_id(b"fr02");
    world.load_system(system);
    assert!(world.load_asteroid_fields(system) > 0);
    let ship = |world: &mut game_sim::object::World, at: Vector, player: u32| {
        let spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            at,
            Matrix::IDENTITY,
        );
        let h = world.spawn_ship(system, &spawn).expect("a ship");
        let o = world.get_mut(h).unwrap();
        o.simple.owner_player = player;
        h
    };
    let mut start = Vector::ZERO;
    let mut _scout = None;
    for (dx, dz) in [
        (7070.0, 8426.0),
        (-7070.0, -8426.0),
        (7070.0, -8426.0),
        (-7070.0, 8426.0),
        (9000.0, 0.0),
        (0.0, 9000.0),
    ] {
        start = Vector::new(3632.0 + dx, 0.0, 2547.0 + dz);
        _scout = Some(ship(&mut world, start, 0));
        for _ in 0..30 {
            world.step(system, 1.0 / 30.0);
        }
        let n: usize = world
            .asteroid_fields(system)
            .iter()
            .filter(|f| f.field.zone == Some(create_id(b"Zone_fr02_minefield")))
            .map(|f| f.cubes.len())
            .sum();
        println!("at {dx} {dz}: {n} cubes");
        if n > 0 {
            break;
        }
    }
    let zone = create_id(b"Zone_fr02_minefield");
    for f in world.asteroid_fields(system) {
        let z = f
            .field
            .zone
            .and_then(|z| world.data().universe.zones.get(&z));
        println!(
            "field zone {:x?} ours {} cubes {} with rocks {} fill {} cube {} near {}",
            f.field.zone,
            f.field.zone == Some(zone),
            f.cubes.len(),
            f.cubes.values().filter(|c| !c.objects.is_empty()).count(),
            f.field.fill_dist,
            f.field.cube_size,
            f.near_field(z, start)
        );
    }
    println!(
        "scout {:?}",
        world
            .get(_scout.unwrap())
            .map(|o| (o.engine.position, o.dead))
    );
    let (mut cells, mut empty, mut mines) = (0, 0, Vec::new());
    for f in world
        .asteroid_fields(system)
        .iter()
        .filter(|f| f.field.zone == Some(zone))
    {
        for c in f.cubes.values().filter(|c| !c.objects.is_empty()) {
            cells += 1;
            let mut m = Matrix::IDENTITY;
            let seen = game_sim::data::asteroid::compute_cube_orientation(
                c.id,
                &mut m,
                &f.field.rotations,
                0.200000003,
            );
            if seen {
                continue;
            }
            empty += 1;
            for &h in &c.objects {
                if let Some(o) = world.get(h)
                    && let KindData::Asteroid(a) = &o.data
                    && a.armed.is_some()
                {
                    mines.push((h, o.engine.position));
                }
            }
        }
    }
    println!(
        "cells with rocks on the server {cells}, of them empty for a player {empty}, mines in those {}",
        mines.len()
    );
    let near = |a: Vector, b: Vector| {
        ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
    };
    let (mine, at) = *mines
        .iter()
        .max_by(|a, b| near(a.1, start).total_cmp(&near(b.1, start)))
        .expect("a mine");
    let id = world.get(mine).unwrap().simple.id;
    let _ = world.take_events();
    let p = ship(&mut world, Vector::new(at.x + 60.0, at.y, at.z), 1);
    let full = (world.get(p).unwrap().simple.hit_pts, shield(&world, p));
    for i in 0..60 {
        world.step(system, 1.0 / 30.0);
        for ev in world.take_events() {
            if let game_sim::object::world::WorldEvent::MineExplosion { mine, .. } = ev {
                println!("step {i}: mine {mine:#x} (chosen {id:#x})");
            }
        }
    }
    println!(
        "hull and shield before {full:?} after {:?}",
        (world.get(p).map(|o| o.simple.hit_pts), shield(&world, p))
    );
}

fn shield(world: &game_sim::object::World, h: game_sim::object::ObjHandle) -> Option<String> {
    let eq = world.get(h)?.as_equipped()?;
    let s = eq.equipment.first(game_sim::equip::types::SHIELD)?;
    Some(format!(
        "{:?}",
        match &s.kind {
            game_sim::equip::EquipKind::Shield(s) => s.hit_pts,
            _ => -1.0,
        }
    ))
}
