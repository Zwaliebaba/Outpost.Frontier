//! The player's records the receiver keeps of the ship (the selected
//! character's collision groups and hull, `PlayerState::equipment`) on the
//! original data (`outdir/`, decision O15): `SendServerSetShipArch`'s reset
//! of the collision groups to the new archetype's undamaged list
//! (`SetPlayerShipArchetypeIdbaseline`, `character_select_equip.cpp:315-345`)
//! and `SendServerDamageObject`'s loop over the player's ship
//! (`client_iclient_space.cpp:1354-1390`).
//!
//! Without the data each prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::ClientReceiver;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::ToClient;
use game_sim::protocol::records::{CollisionGroup, DamageEntry, DamageList, EquipRecord};
use game_sim::protocol::to_client::{CharacterRecord, DamageObject, SetShipArch};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A single-player world over `outdir/` with he01 loaded and a fighter in
/// it, its equipment from the player's loadout.
fn world() -> Option<(World, ObjHandle)> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let world_config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world =
        World::new(Arc::new(data), world_config).with_assets(Assets::new(root.join("data")));
    let he01 = create_id(b"he01");
    world.load_system(he01);
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(-33000.0, 3000.0, -28000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(he01, &spawn).ok()?;
    Some((world, ship))
}

/// The archetype's groups at full health, in its order.
fn undamaged(world: &World, arch: u32) -> Vec<CollisionGroup> {
    world.data().archetypes.ships[&arch]
        .eq_obj
        .collision_groups
        .iter()
        .map(|g| CollisionGroup {
            id: g.id,
            health: 1.0,
        })
        .collect()
}

/// The receiver with the ship registered as the player's and a selected
/// character of `arch` whose groups are `groups`.
fn receiver(
    world: &World,
    ship: ObjHandle,
    arch: u32,
    groups: Vec<CollisionGroup>,
) -> ClientReceiver {
    let mut r = ClientReceiver::new(true);
    r.login.connection_id = 1;
    r.objects.physics_active = true;
    let id = world.get(ship).unwrap().simple.id;
    r.objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: arch,
            handle: Some(ship),
            remote_physics: false,
        },
        world,
    );
    r.player.character_id = id;
    r.player.ship_arch = arch;
    r.login.selected = Some(CharacterRecord {
        ship_archetype: arch,
        hull_status: 1.0,
        collision_groups: groups,
        ..CharacterRecord::default()
    });
    r
}

fn groups(r: &ClientReceiver) -> &[CollisionGroup] {
    &r.login.selected.as_ref().unwrap().collision_groups
}

#[test]
fn a_new_ship_archetype_resets_the_collision_groups() {
    let Some((mut world, ship)) = world() else {
        println!("notice: outdir/ has no data; nothing compared");
        return;
    };
    let fighter = create_id(b"he_fighter");
    let full = undamaged(&world, fighter);
    assert!(!full.is_empty(), "he_fighter's [CollisionGroup] sections");
    let damaged = vec![CollisionGroup {
        id: full[0].id,
        health: 0.25,
    }];
    let other = create_id(b"li_fighter");
    let mut r = receiver(&world, ship, other, damaged.clone());

    // The same archetype again changes nothing.
    r.deliver(
        Some(&mut world),
        1,
        ToClient::Server(SetShipArch { value: other }.into()),
    );
    assert_eq!(groups(&r), damaged.as_slice());

    // A new one: its groups at full health, in the archetype's order.
    r.deliver(
        Some(&mut world),
        1,
        ToClient::Server(SetShipArch { value: fighter }.into()),
    );
    assert_eq!(r.player.ship_arch, fighter);
    assert_eq!(groups(&r), full.as_slice());

    // An id with no ship archetype: the groups cleared (and the error
    // reported).
    r.deliver(
        Some(&mut world),
        1,
        ToClient::Server(SetShipArch { value: 0x1234_5678 }.into()),
    );
    assert!(groups(&r).is_empty());

    // The empty id: cleared, nothing looked up.
    r.deliver(
        Some(&mut world),
        1,
        ToClient::Server(SetShipArch { value: fighter }.into()),
    );
    r.deliver(
        Some(&mut world),
        1,
        ToClient::Server(SetShipArch { value: 0 }.into()),
    );
    assert!(groups(&r).is_empty());
}

#[test]
fn the_player_ships_damage_updates_the_players_records() {
    let Some((mut world, ship)) = world() else {
        println!("notice: outdir/ has no data; nothing compared");
        return;
    };
    let fighter = create_id(b"he_fighter");
    let full = undamaged(&world, fighter);
    let mut r = receiver(&world, ship, fighter, full.clone());

    // The player's list as the select gave it: the ship's guns.
    let guns: Vec<(u16, u32, Vec<u8>)> = {
        let eq = world.get(ship).and_then(|o| o.as_equipped()).unwrap();
        eq.equipment
            .traverse(game_sim::equip::types::GUN, false)
            .into_iter()
            .filter_map(|s| eq.equipment.get(s))
            .map(|e| {
                let hp = e
                    .mount
                    .as_ref()
                    .map(|m| m.hardpoint.clone())
                    .unwrap_or_default();
                (e.id, e.arch_id, hp)
            })
            .collect()
    };
    assert!(guns.len() >= 2, "the loadout's guns");
    let mut records: Vec<EquipRecord> = guns
        .iter()
        .map(|(id, arch, hp)| {
            let mut hardpoint = hp.clone();
            hardpoint.push(0);
            EquipRecord {
                count: 1,
                health: 1.0,
                arch_id: *arch,
                id: *id,
                equipped: 1,
                field_0f: 0,
                hardpoint,
            }
        })
        .collect();
    // An item the ship no longer has.
    records.push(EquipRecord {
        count: 1,
        health: 1.0,
        arch_id: guns[0].1,
        id: 0x7f0,
        equipped: 1,
        field_0f: 0,
        hardpoint: Vec::new(),
    });
    r.player.sync_equipment(records);

    // The damage the server made: the hull at half, the first group at a
    // quarter of its hit points, the first gun's health at a half.
    {
        let o = world.get_mut(ship).unwrap();
        o.simple.hit_pts = o.simple.max_hit_pts * 0.5;
        let eq = o.equipped.as_deref_mut().unwrap();
        let g = &mut eq.arch_groups[0];
        #[allow(clippy::cast_precision_loss)]
        {
            g.hit_pts = g.max_hit_pts as f32 * 0.25;
        }
        let gun = eq.equipment.by_id_mut(guns[0].0).unwrap();
        gun.set_hit_points(gun.hit_points() * 0.5);
    }
    let group_id = world
        .get(ship)
        .unwrap()
        .equipped
        .as_deref()
        .unwrap()
        .arch_groups[0]
        .id;
    let expected_gun_health = world.equip_desc(ship, guns[0].0).unwrap().health;
    let generation = r.player.collision_generation;
    let entry = |sub_obj_id: u16, fate: u8| DamageEntry {
        sub_obj_id,
        fate,
        hit_points: 0.0,
    };
    let message = DamageObject {
        object_id: r.player.character_id,
        damage: DamageList {
            entries: vec![
                entry(game_sim::equip::SUBOBJ_ID_ROOT, 0),
                entry(group_id, 0),
                entry(guns[0].0, 0),
                entry(guns[1].0, 1),
                entry(0x7f0, 0),
            ],
            ..DamageList::default()
        },
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(message.into()));

    let record = r.login.selected.as_ref().unwrap();
    assert_eq!(record.hull_status, 0.5, "the hull scale");
    let group = record
        .collision_groups
        .iter()
        .find(|g| g.id == group_id)
        .unwrap();
    assert_eq!(group.health, 0.25, "the group's relative health");
    assert_eq!(r.player.collision_generation, generation.wrapping_add(1));
    // The first gun stays with its new health, the second (destroyed) and
    // the missing item are taken, the other guns are untouched.
    let ids: Vec<u16> = r.player.equipment.iter().map(|e| e.id).collect();
    let mut expected: Vec<u16> = vec![guns[0].0];
    expected.extend(guns[2..].iter().map(|g| g.0));
    assert_eq!(
        ids, expected,
        "the destroyed gun and the missing item taken"
    );
    assert_eq!(r.player.equipment[0].health, expected_gun_health);
    assert!(expected_gun_health < 1.0);
}

/// `FClientShipGameobj::Slot198` on the player's ship: a cruise disruptor's
/// list ends its cruise, and a hull below a fifth is warned of once until it
/// is above it again.
#[test]
fn a_disruptor_ends_the_players_cruise_and_a_weak_hull_is_warned_of() {
    use game_sim::equip::{EquipKind, types};
    use game_sim::object::Command;

    let Some((mut world, ship)) = world() else {
        println!("notice: outdir/ has no data; nothing compared");
        return;
    };
    let mut r = receiver(&world, ship, create_id(b"he_fighter"), Vec::new());
    let id = r.player.character_id;
    let cruising = |w: &World| {
        let eq = w.get(ship).and_then(|o| o.as_equipped()).unwrap();
        let engine = eq.equipment.first(types::ENGINE).expect("the engine");
        matches!(&engine.kind, EquipKind::Engine(e) if e.cruise_active)
    };
    let hit = |r: &mut ClientReceiver, world: &mut World, cause: u32, destroyed: u8| {
        let damage = DamageList {
            cause,
            destroyed,
            ..DamageList::default()
        };
        let object_id = id;
        let message = DamageObject { object_id, damage };
        r.deliver(Some(world), 1, ToClient::Server(message.into()));
    };
    let engage = Command::EngageCruise {
        engage: true,
        instant: true,
    };
    let _ = world.command(ship, engage);
    assert!(cruising(&world));
    hit(&mut r, &mut world, 1, 0);
    assert!(cruising(&world), "a gun's hit leaves the cruise");
    hit(&mut r, &mut world, 6, 0);
    assert!(!cruising(&world));

    let hull = |w: &mut World, part: f32| {
        let o = w.get_mut(ship).unwrap();
        o.simple.hit_pts = o.simple.max_hit_pts * part;
    };
    let warnings = |r: &ClientReceiver| r.player.nn_voice_requests.len();
    hull(&mut world, 0.5);
    hit(&mut r, &mut world, 1, 0);
    assert_eq!(warnings(&r), 0);
    hull(&mut world, 0.1);
    hit(&mut r, &mut world, 1, 1);
    assert_eq!(warnings(&r), 0, "not by the list that destroys the ship");
    hit(&mut r, &mut world, 1, 0);
    hit(&mut r, &mut world, 1, 0);
    let line = (create_id(b"hull_breach_imminent"), false);
    assert_eq!(r.player.nn_voice_requests, [line], "once");
    hull(&mut world, 0.5);
    hit(&mut r, &mut world, 1, 0);
    hull(&mut world, 0.1);
    hit(&mut r, &mut world, 1, 0);
    assert_eq!(warnings(&r), 2, "again after it recovered");
}

/// `FClientShipGameobj::notify` on the player's ship: a cargo that expired,
/// and an engine's collision group below a twentieth.
#[test]
fn expired_cargo_and_a_critical_engine_are_spoken_of() {
    use game_sim::equip::{EquipKind, types};

    let Some((mut world, ship)) = world() else {
        println!("notice: outdir/ has no data; nothing compared");
        return;
    };
    let mut r = receiver(&world, ship, create_id(b"he_fighter"), Vec::new());
    let object_id = r.player.character_id;
    let (cargo, group) = {
        let eq = world
            .get_mut(ship)
            .unwrap()
            .equipped
            .as_deref_mut()
            .unwrap();
        let cargo = eq.equipment.traverse(types::CARGO, false);
        let cargo = cargo.into_iter().filter_map(|s| eq.equipment.get(s));
        let cargo = cargo
            .filter(|e| matches!(e.kind, EquipKind::Cargo(_)))
            .map(|e| e.id)
            .next()
            .expect("the loadout's cargo");
        let g = &mut eq.arch_groups[0];
        g.group_type |= 0x100;
        #[allow(clippy::cast_precision_loss)]
        {
            g.hit_pts = g.max_hit_pts as f32 * 0.04;
        }
        (cargo, g.id)
    };
    let mut lines = |cause: u32, sub_obj_id: u16, fate: u8| {
        let entry = DamageEntry {
            sub_obj_id,
            fate,
            hit_points: 0.0,
        };
        let damage = DamageList {
            cause,
            entries: vec![entry],
            ..DamageList::default()
        };
        let message = DamageObject { object_id, damage };
        r.deliver(Some(&mut world), 1, ToClient::Server(message.into()));
        std::mem::take(&mut r.player.nn_voice_requests)
    };
    let said = |line: &[u8]| vec![(create_id(line), false)];
    assert_eq!(lines(0x14, cargo, 0), [], "part of a stack");
    assert_eq!(lines(1, cargo, 1), [], "shot, not expired");
    assert_eq!(lines(0x14, cargo, 1), said(b"cargo_expired"));
    assert_eq!(lines(1, group, 0), said(b"engine_critical"));
}

/// Makes `from` feel `value` about `to` (`Vibe::AdjustAttitude`); a ship
/// without a vibe gets one first.
fn set_attitude(world: &mut World, from: ObjHandle, to: ObjHandle, value: f32) {
    let mut vibe_of = |h: ObjHandle| {
        let o = world.get(h).expect("the ship");
        let (id, vibe) = (o.simple.id.cast_signed(), o.as_equipped().unwrap().vibe);
        if vibe != -1 {
            return vibe;
        }
        assert_eq!(world.vibes().0.alloc(id), 0);
        world
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
            .unwrap()
            .vibe = id;
        id
    };
    let (a, b) = (vibe_of(from), vibe_of(to));
    let (vibes, reputation) = world.vibes();
    assert_eq!(vibes.adjust_attitude(a, b, value, reputation), 0);
}

/// PT118, `StarSysNoteDamage`: a ship's damage calls for the battle music
/// when a hostile hits the player's ship or the player's ship hits a
/// hostile; neither a neutral's hit nor one between two others does.
#[test]
fn a_hit_between_the_player_and_a_hostile_calls_for_battle_music() {
    let Some((mut world, ship)) = world() else {
        println!("notice: outdir/ has no data; nothing compared");
        return;
    };
    let arch = create_id(b"he_fighter");
    let mut r = receiver(&world, ship, arch, Vec::new());
    let own = r.player.character_id;
    let mut other = |x: f32| {
        let spawn = ShipSpawn::new(
            arch,
            create_id(b"li_p_he_fighter_loadout01"),
            Vector::new(x, 3000.0, -28000.0),
            Matrix::IDENTITY,
        );
        let h = world.spawn_ship(create_id(b"he01"), &spawn).unwrap();
        let id = world.get(h).unwrap().simple.id;
        r.objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: arch,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
        (h, id)
    };
    let ((hostile, hostile_id), (neutral, neutral_id)) = (other(-32000.0), other(-31000.0));
    set_attitude(&mut world, hostile, ship, -1.0);
    set_attitude(&mut world, neutral, ship, 0.0);
    let mut hit = |victim: u32, inflictor: u32| {
        let damage = DamageList {
            cause: 1,
            inflictor_id: inflictor,
            ..DamageList::default()
        };
        let object_id = victim;
        let message = DamageObject { object_id, damage };
        r.deliver(Some(&mut world), 1, ToClient::Server(message.into()));
        std::mem::take(&mut r.player.battle_noted)
    };
    assert!(hit(own, hostile_id));
    assert!(hit(hostile_id, own));
    assert!(!hit(own, neutral_id));
    assert!(!hit(neutral_id, own));
    assert!(!hit(neutral_id, hostile_id));
    assert!(!hit(own, 0), "by nobody");
}
