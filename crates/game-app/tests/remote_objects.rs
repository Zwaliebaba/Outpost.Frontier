//! The objects a client of a remote server makes for itself from the
//! server's packets (`client_iclient_space.cpp:620-1093`): containers,
//! mines, missiles and counter-measures in its own world, the damage the
//! server tells it of, and their deaths. The original data in `outdir/` is
//! read; without it a test does nothing.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind, ObjectView};
use game_app::receiver::ClientReceiver;
use game_app::space_frame::{LocalPlayer, simulate};
use game_sim::data::archetype::equipment::EquipmentKind;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::EquipKind;
use game_sim::object::world::{Assets, ProjectileSpawn, ShipSpawn, WorldConfig};
use game_sim::object::{KindData, ObjHandle, ObjectKind, World};
use game_sim::protocol::common::{
    ActivateCruise, ActivateEquip, FireWeapon, JettisonCargo, SetTarget,
};
use game_sim::protocol::fmtstr::FmtStr;
use game_sim::protocol::records::{CreateObject, DamageEntry, DamageList};
use game_sim::protocol::to_client::{
    ActivateObject, CharacterRecord, CreateCounter, CreateGuided, CreateLoot, CreateMine,
    CreateShip, CreateShipOwner, CreateSolar, DamageObject, DestroyObject, LootRecord,
    MiscObjUpdate, ObjectCargoUpdate, RemoteObjectCargoUpdate, UseItem,
};
use game_sim::protocol::{ClientMessage, CommonMessage, ServerMessage, ToClient, ToServer};
use neuron_core::catalog::{TextCatalog, TextCatalogs};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

/// The player's connection on the server.
const CONNECTION: u32 = 3;
/// A frame.
const DT: f32 = 1.0 / 30.0;
/// The player's ship.
const SHIP: u32 = 0x101;
/// Another ship, the server's.
const OTHER: u32 = 0x102;

struct Client {
    world: World,
    system: u32,
    r: ClientReceiver,
}

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A client in a remote server's system with the player's ship and another
/// 500 m ahead of it.
fn client() -> Option<Client> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: false,
        server_physics: false,
        ..WorldConfig::default()
    };
    let world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let mut r = ClientReceiver::new(false);
    r.single_player = false;
    let system = create_id(b"he01");
    r.login.connection_id = CONNECTION;
    r.login.selected = Some(CharacterRecord {
        system_id: system,
        ..CharacterRecord::default()
    });
    r.player.character_id = SHIP;
    let mut c = Client { world, system, r };
    c.world.load_system(system);
    c.ship(SHIP, CONNECTION, Vector::ZERO);
    c.ship(OTHER, 0, Vector::new(0.0, 0.0, -500.0));
    Some(c)
}

macro_rules! client {
    () => {
        match client() {
            Some(c) => c,
            None => {
                println!("notice: outdir/ has no data; nothing was run");
                return;
            }
        }
    };
}

impl Client {
    fn ship(&mut self, id: u32, owner: u32, at: Vector) -> ObjHandle {
        self.moving_ship(id, owner, at, Vector::ZERO)
    }

    fn moving_ship(&mut self, id: u32, owner: u32, at: Vector, velocity: Vector) -> ObjHandle {
        let mut spawn = ShipSpawn::new(
            create_id(b"ge_fighter"),
            create_id(b"msn_playerloadout"),
            at,
            Matrix::IDENTITY,
        );
        spawn.id = Some(id);
        spawn.owner_player = owner;
        spawn.velocity = velocity;
        let h = self
            .world
            .spawn_ship(self.system, &spawn)
            .expect("the ship");
        let object = ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: spawn.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        self.r.objects.register(object, &self.world);
        h
    }

    fn deliver(&mut self, m: impl Into<ServerMessage>) {
        let m = ToClient::Server(m.into());
        self.r.deliver(Some(&mut self.world), CONNECTION, m);
    }

    /// The first equipment archetype `pick` takes, and its small id.
    fn archetype(&self, pick: impl Fn(&EquipmentKind) -> bool) -> (u32, u16) {
        let a = &self.world.data().archetypes;
        let id = a.equipment.iter().find(|(_, e)| pick(&e.kind));
        let id = *id.expect("an archetype of the kind").0;
        (id, a.large_to_small(id))
    }

    fn frame(&mut self) -> Vec<ToServer> {
        let player = LocalPlayer {
            connection: CONNECTION,
            ship: SHIP,
            collisions_suppressed: self.r.player.collisions_suppressed(DT),
        };
        let hits = &mut Default::default();
        simulate(
            &mut self.world,
            &self.r.objects,
            self.system,
            player,
            DT,
            hits,
        )
    }

    fn of(&self, id: u32, kind: ClientObjectKind) -> ObjHandle {
        let (_, o) = self.r.objects.find(id, 0).expect("the client's record");
        assert_eq!(o.kind, kind);
        let h = o.handle.expect("the client's object");
        assert_eq!(self.world.find(id), Some(h));
        assert!(self.world.rc_active(h), "it follows the server's samples");
        assert_eq!(self.world.get(h).expect("object").simple.owner_player, 0);
        h
    }
}

#[test]
fn a_container_is_made_from_its_record() {
    let mut c = client!();
    let (container, small) = c.archetype(|k| matches!(k, EquipmentKind::LootCrate));
    let (contents, contents_small) = c.archetype(|k| matches!(k, EquipmentKind::Mine { .. }));
    c.deliver(CreateLoot {
        owner_id: OTHER,
        kind: 1,
        loot: vec![LootRecord {
            loot_id: 0x200,
            contents: contents_small,
            contents_hit_points: 12.0,
            units: 7,
            container: small,
            hit_points: 5.0,
            name_override: 9,
            position: [10.0, 20.0, 30.0],
            velocity: [0.0; 3],
            orientation: [1.0, 0.0, 0.0, 0.0],
            marked_by: 0,
            temporary: 1,
        }],
    });
    let h = c.of(0x200, ClientObjectKind::Loot);
    let o = c.world.get(h).expect("the container");
    assert_eq!((o.kind, o.archetype), (ObjectKind::Loot, container));
    assert_eq!(o.engine.position, Vector::new(10.0, 20.0, 30.0));
    let KindData::Loot(l) = &o.data else {
        panic!("a container");
    };
    assert_eq!((l.contents_arch, l.units), (contents, 7));
    assert_eq!((l.owner_id, l.name_id, l.temporary), (OTHER, 9, true));
    assert_eq!(l.contents_hit_pts, 12.0);
    // A jettison: the owner's cargo sound.
    assert_eq!(c.r.cargo_jettisons, [OTHER]);

    // A shot at the contents costs a unit once they are spent.
    let damage = |hit_points| DamageObject {
        object_id: 0x200,
        damage: DamageList {
            entries: vec![DamageEntry {
                sub_obj_id: 0x20,
                fate: 0,
                hit_points,
            }],
            ..DamageList::default()
        },
    };
    c.deliver(damage(4.0));
    c.deliver(damage(0.0));
    let refill = c.world.data().archetypes.equipment[&contents].root.hit_pts;
    let KindData::Loot(l) = &c.world.get(h).expect("the container").data else {
        panic!("a container");
    };
    assert_eq!((l.units, l.contents_hit_pts), (6, refill));
}

#[test]
fn dropped_munitions_and_missiles_outlive_their_lifetime_until_the_server_ends_them() {
    const QUARTER: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let mut c = client!();
    let (mine, mine_small) = c.archetype(|k| matches!(k, EquipmentKind::Mine { .. }));
    let (counter, _) = c.archetype(|k| matches!(k, EquipmentKind::CounterMeasure { .. }));
    let (missile, missile_small) = c.archetype(
        |k| matches!(k, EquipmentKind::Munition(m) if m.motor != 0 && m.detonation_dist_sq > 0.0),
    );
    c.deliver(CreateMine {
        obj_id: 0x201,
        archetype: mine_small,
        owner_id: OTHER,
        sub_obj_id: 0x21,
        position: [0.0, 300.0, 0.0],
        orientation: [1.0, 0.0, 0.0, 0.0],
        ..CreateMine::default()
    });
    c.deliver(CreateCounter {
        archetype: counter,
        obj_id: 0x202,
        field_08: 0,
        owner_id: OTHER,
        sub_obj_id: 0x22,
        orientation: [1.0, 0.0, 0.0, 0.0],
        position: [0.0, 600.0, 0.0],
        velocity: [0.0, 5.0, 0.0],
        field_3c: [0.0; 3],
    });
    c.deliver(CreateGuided {
        archetype: missile_small,
        owner_id: OTHER,
        sub_obj_id: 0x23,
        target_id: SHIP,
        target_sub_obj_id: 1,
        obj_id: 0x203,
        position: [0.0, 900.0, 0.0],
        // A quarter turn about y: it flies toward -x.
        orientation: game_sim::protocol::quantise_orientation([QUARTER, 0.0, QUARTER, 0.0]),
        ..CreateGuided::default()
    });
    let mut made = Vec::new();
    for (id, kind, archetype) in [
        (0x201, ClientObjectKind::Mine, mine),
        (0x202, ClientObjectKind::CounterMeasure, counter),
        (0x203, ClientObjectKind::Guided, missile),
    ] {
        let h = c.of(id, kind);
        assert_eq!(c.world.get(h).expect("munition").archetype, archetype);
        made.push(h);
    }
    let KindData::Guided(g) = &c.world.get(made[2]).expect("the missile").data else {
        panic!("a missile");
    };
    let player = c.r.objects.find(SHIP, 1).and_then(|(_, o)| o.handle);
    assert_eq!((g.target, g.sub_target), (player, 1));
    assert!(g.phantom.is_none(), "the proximity fuse is the server's");
    // The owner's launchers fire toward what they let go.
    let launched: Vec<_> = c.r.munitions_created.iter().map(|m| m.launcher).collect();
    assert_eq!(launched, [0x21, 0x22, 0x23]);
    // The missile's along its flight, from the packet's four bytes (PT272).
    let aim = c.r.munitions_created[2].target;
    assert!(aim.x < -0.99e10 && aim.z.abs() < 2.0e8, "{aim:?}");

    for &h in &made {
        let o = c.world.get_mut(h).expect("munition");
        o.as_projectile_mut().expect("a projectile").lifetime = 0.01;
    }
    for _ in 0..3 {
        c.frame();
    }
    for &h in &made {
        assert!(c.world.get(h).is_some_and(|o| !o.dead), "still there");
    }

    // The server's destroy: the object is this connection's while it dies.
    c.deliver(DestroyObject {
        object_id: 0x203,
        field_04: 1,
    });
    let [death] = c.r.deaths.as_slice() else {
        panic!("one death: {:?}", c.r.deaths);
    };
    assert_eq!((death.id, death.destroy_type), (0x203, 1));
    assert_eq!(death.handle, made[2]);
    let dying = c.world.get(made[2]).expect("the missile");
    assert_eq!(dying.simple.owner_player, CONNECTION);
}

#[test]
fn the_players_death_is_told_to_the_space_frame() {
    let mut c = client!();
    c.deliver(DestroyObject {
        object_id: SHIP,
        field_04: 1,
    });
    assert_eq!(c.r.player_death, Some(1), "the zero hull and the camera");
    assert_eq!(c.r.deaths.len(), 1);
}

#[test]
fn damage_is_written_to_the_clients_own_ship() {
    let mut c = client!();
    let h = c.r.objects.find(OTHER, 1).and_then(|(_, o)| o.handle);
    let h = h.expect("the other ship");
    let gun = {
        let o = c.world.get(h).expect("ship");
        let eq = o.equipped.as_deref().expect("equipment");
        let attached = eq.equipment.iter().find(|e| e.attached.is_some());
        attached.expect("an attached item").id
    };
    let entry = |sub_obj_id, hit_points| DamageEntry {
        sub_obj_id,
        fate: 0,
        hit_points,
    };
    c.deliver(DamageObject {
        object_id: OTHER,
        damage: DamageList {
            entries: vec![entry(1, 77.0), entry(2, 5.0), entry(gun, 3.0)],
            ..DamageList::default()
        },
    });
    let o = c.world.get(h).expect("ship");
    let eq = o.equipped.as_deref().expect("equipment");
    assert_eq!((o.simple.hit_pts, eq.power), (77.0, 5.0));
    let item = eq.equipment.by_id(gun).expect("the item");
    assert_eq!(item.hit_points(), 3.0);
}

/// A shot of `owner` at the other ship: what the client reports, and
/// whether the shot ended.
fn shoot(owner: u32) -> Option<(usize, bool)> {
    let mut c = client()?;
    let (munition, _) =
        c.archetype(|k| matches!(k, EquipmentKind::Munition(m) if m.motor == 0 && m.seeker == 0));
    let shot = ProjectileSpawn {
        archetype: munition,
        owner,
        position: Vector::new(0.0, 0.0, -400.0),
        orientation: Matrix::IDENTITY,
        velocity: Vector::new(0.0, 0.0, -600.0),
        target: None,
        angular_velocity: Vector::ZERO,
    };
    let h = c.world.create_bullet(c.system, &shot).expect("the shot");
    let mut reports = 0;
    let mut stopped = false;
    for _ in 0..10 {
        let out = c.frame();
        reports += out
            .iter()
            .filter(|m| matches!(m, ToServer::Client(ClientMessage::MunCollision(_))))
            .count();
        stopped |= c
            .world
            .get(h)
            .is_none_or(|_| c.world.velocity(h) == Vector::ZERO);
    }
    Some((reports, stopped))
}

#[test]
fn only_the_players_own_shots_are_reported() {
    let Some(own) = shoot(SHIP) else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    assert_eq!(own, (1, true));
    assert_eq!(shoot(0x999), Some((0, true)));
}

#[test]
fn a_solar_that_appears_over_the_players_ship_lifts_it_clear() {
    let mut c = client!();
    let station = c
        .world
        .data()
        .archetypes
        .large_to_small(create_id(b"smallstation1"));
    let ship = c.r.objects.find(SHIP, 1).and_then(|(_, o)| o.handle);
    let ship = ship.expect("the player's ship");
    let solar = |obj_id, position| CreateSolar {
        object: CreateObject {
            obj_id,
            archetype: station,
            position,
            orientation: [0x80, 0x80, 0x80, 0xff],
            hull: 0xff,
            ..CreateObject::default()
        },
        ..CreateSolar::default()
    };
    // Far away: the ship stays.
    c.deliver(solar(0x301, [90_000.0, 0.0, 0.0]));
    assert_eq!(
        c.world.get(ship).expect("ship").engine.position,
        Vector::ZERO
    );
    // Over it, its centre above the ship's: the ship goes below.
    c.deliver(solar(0x302, [5.0, 10.0, 0.0]));
    let handle = c.r.objects.find(0x302, 2).and_then(|(_, o)| o.handle);
    let (radius, centre) = c.world.physical_radius_r(handle.expect("the solar"));
    let (own, _) = c.world.physical_radius_r(ship);
    let at = c.world.get(ship).expect("ship").engine.position;
    assert_eq!((at.x, at.z), (centre.x, centre.z));
    let away = (f64::from(own) + f64::from(radius)) as f32;
    let side = if centre.y < 0.0 { away } else { -away };
    assert!(
        (at.y - centre.y - side).abs() < 0.01,
        "{at:?} {centre:?} {away}"
    );
}

#[test]
fn a_ships_cargo_and_group_follow_the_server() {
    let mut c = client!();
    let h = c.r.objects.find(OTHER, 1).and_then(|(_, o)| o.handle);
    let h = h.expect("the other ship");
    let (goods, _) = c.archetype(|k| matches!(k, EquipmentKind::Mine { .. }));
    let hit_pts = c.world.data().archetypes.equipment[&goods].root.hit_pts;
    let update = |count, status| ObjectCargoUpdate {
        object_id: OTHER,
        arch_id: goods,
        equip_id: 0x70,
        count,
        status,
        mission: 0,
    };
    let stack = |c: &Client| {
        let eq = c.world.get(h).and_then(|o| o.equipped.as_deref());
        let item = eq.and_then(|eq| eq.equipment.by_id(0x70))?;
        match &item.kind {
            EquipKind::Cargo(cargo) => Some((cargo.count, cargo.hit_pts)),
            _ => None,
        }
    };
    assert_eq!(stack(&c), None);
    c.deliver(update(5, 1.0));
    assert_eq!(stack(&c), Some((5, hit_pts)));
    c.deliver(update(3, 0.5));
    assert_eq!(stack(&c), Some((3, hit_pts * 0.5)));
    // The whole hold of the ship: a stack the list does not name is empty.
    c.deliver(RemoteObjectCargoUpdate {
        object_id: OTHER,
        flag: 0,
        records: Vec::new(),
    });
    assert_eq!(stack(&c).map(|s| s.0), Some(0));

    c.deliver(MiscObjUpdate {
        flags: 0x09,
        field_28: OTHER,
        field_34: 6,
        ..MiscObjUpdate::default()
    });
    let ship = c.world.get(h).and_then(|o| o.as_ship()).expect("the ship");
    assert_eq!(ship.group_id, 6);
}

#[test]
fn a_gate_opens_when_the_server_says_so() {
    let mut c = client!();
    let solars = c.world.load_system_solars(c.system);
    let gate = solars.into_iter().find(|&h| {
        let o = c.world.get(h).expect("a solar");
        game_sim::object::solar::is_system_gate(o.simple.type_bits)
    });
    let gate = gate.expect("Cinderwell has a gate");
    let id = c.world.get(gate).expect("the gate").simple.id;
    let object = ClientObject {
        id,
        kind: ClientObjectKind::Solar,
        archetype: 0,
        handle: Some(gate),
        remote_physics: false,
    };
    c.r.objects.register(object, &c.world);
    for on in [true, false] {
        c.deliver(ActivateObject {
            object_id: id,
            activate: u8::from(on),
            field_08: 0,
        });
        assert_eq!(c.world.activate_state(gate), (vec![on], on));
    }
}

/// PT150: the doors of a docking ring and of another ship's cargo bay move
/// in a remote client's own world, from where its scene draws them.
#[test]
fn a_remote_servers_word_moves_the_doors() {
    let mut c = client!();
    let ring = create_id(b"he01_02_dock_ring");
    c.world
        .load_system_solars_where(c.system, |s| s.nickname == ring);
    let object = ClientObject {
        id: ring,
        kind: ClientObjectKind::Solar,
        archetype: create_id(b"dock_ring"),
        handle: Some(c.world.find(ring).expect("the ring")),
        remote_physics: false,
    };
    c.r.objects.register(object, &c.world);
    // As the client does it when it enters the system: its solars update
    // from the partition.
    c.r.objects.rebuild_spatial(&c.world);
    let doors = |c: &Client, id: u32| {
        let (_, object) = c.r.objects.find(id, 0).expect("its record");
        c.world.moving_parts(object)
    };
    let (ring_shut, bay_shut) = (doors(&c, ring), doors(&c, OTHER));
    assert!(!ring_shut.is_empty() && !bay_shut.is_empty());
    let _ = c.frame();
    assert_eq!(doors(&c, ring), ring_shut, "nothing moves by itself");
    assert_eq!(doors(&c, OTHER), bay_shut);

    c.deliver(ActivateObject {
        object_id: ring,
        activate: 1,
        field_08: 0,
    });
    let (goods, _) = c.archetype(|k| matches!(k, EquipmentKind::Mine { .. }));
    c.deliver(ObjectCargoUpdate {
        object_id: OTHER,
        arch_id: goods,
        equip_id: 0x70,
        count: 5,
        status: 1.0,
        mission: 0,
    });
    let jettison = JettisonCargo {
        object_id: OTHER,
        item_id: 0x70,
        count: 1,
    };
    common(&mut c, jettison);
    for _ in 0..15 {
        let _ = c.frame();
    }
    assert_ne!(doors(&c, ring), ring_shut, "the ring opens");
    assert_ne!(doors(&c, OTHER), bay_shut, "the bay opens");
}

/// A ship of the player `b` flies into one of the player `a`: the hits the
/// client reports in a second, with the player's collisions suppressed for `pause`.
fn touch(a: u32, b: u32, pause: Option<f64>) -> Option<usize> {
    let mut c = client()?;
    c.ship(0x111, a, Vector::new(0.0, 5000.0, 0.0));
    let (at, velocity) = (
        Vector::new(0.0, 5000.0, 60.0),
        Vector::new(0.0, 0.0, -200.0),
    );
    c.moving_ship(0x112, b, at, velocity);
    c.r.player.collision_pause = pause;
    let mut hits = 0;
    for _ in 0..30 {
        let out = c.frame();
        hits += out
            .iter()
            .filter(|m| matches!(m, ToServer::Client(ClientMessage::ObjCollision(_))))
            .count();
    }
    Some(hits)
}

#[test]
fn only_the_players_own_ship_collides() {
    let Some(own) = touch(CONNECTION, 0, None) else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    assert!(own > 0, "the other hits the player's ship");
    assert_eq!(touch(0, 9, None), Some(0), "two ships of others");
    // The launch's pause: 7 s, longer than the test's second.
    assert_eq!(touch(CONNECTION, 0, Some(7.0)), Some(0));
    // One that is over before the hit.
    assert!(touch(CONNECTION, 0, Some(0.1)).is_some_and(|n| n > 0));
}

/// The first item of the ship `id` that `pick` takes.
fn item(c: &Client, id: u32, pick: impl Fn(&EquipKind) -> bool) -> (ObjHandle, u16) {
    let h = c.r.objects.find(id, 1).and_then(|(_, o)| o.handle);
    let h = h.expect("the ship");
    let eq = c.world.get(h).and_then(|o| o.equipped.as_deref());
    let mut items = eq.expect("equipment").equipment.iter();
    (h, items.find(|e| pick(&e.kind)).expect("the item").id)
}

fn common(c: &mut Client, m: impl Into<CommonMessage>) {
    let m = ToClient::Common(m.into());
    c.r.deliver(Some(&mut c.world), CONNECTION, m);
}

#[test]
fn another_ships_target_shots_and_cargo_are_the_servers() {
    let mut c = client!();
    let (other, gun) = item(&c, OTHER, |k| matches!(k, EquipKind::Gun(_)));
    let player = c.r.objects.find(SHIP, 1).and_then(|(_, o)| o.handle);
    for sub_obj_id in [0, gun] {
        let target = SetTarget {
            object_id: OTHER,
            target_id: SHIP,
            sub_obj_id,
            target_sub_obj_id: 1,
        };
        common(&mut c, target);
    }
    let ship = c
        .world
        .get(other)
        .and_then(|o| o.as_ship())
        .expect("a ship");
    assert_eq!((ship.target, ship.sub_target), (player, 1));
    let locked = c.world.gun_target(other, gun).map(|(t, _)| t);
    assert_eq!(locked, Some(player));

    // A target that comes into view after it was given.
    let later = SetTarget {
        object_id: OTHER,
        target_id: 0x103,
        sub_obj_id: gun,
        target_sub_obj_id: 1,
    };
    common(&mut c, later);
    assert_eq!(c.world.gun_target(other, gun).and_then(|(t, _)| t), None);
    let late = c.ship(0x103, 0, Vector::new(0.0, 0.0, 800.0));
    c.r.apply_sub_target(&mut c.world, OTHER, gun);
    let locked = c.world.gun_target(other, gun).map(|(t, _)| t);
    assert_eq!(locked, Some(Some(late)));

    let shot = FireWeapon {
        object_id: OTHER,
        hardpoints: vec![gun],
        ..FireWeapon::default()
    };
    common(&mut c, shot);
    assert_eq!(c.r.remote_fires.len(), 1);

    // A stack of 5: 2 used, 1 jettisoned; the bay opens for the latter.
    let (goods, _) = c.archetype(|k| matches!(k, EquipmentKind::Mine { .. }));
    c.deliver(ObjectCargoUpdate {
        object_id: OTHER,
        arch_id: goods,
        equip_id: 0x70,
        count: 5,
        status: 1.0,
        mission: 0,
    });
    c.deliver(UseItem {
        object_id: OTHER,
        equip_id: 0x70,
        count: 2,
    });
    let jettison = JettisonCargo {
        object_id: OTHER,
        item_id: 0x70,
        count: 1,
    };
    common(&mut c, jettison);
    let eq = c.world.get(other).and_then(|o| o.equipped.as_deref());
    match &eq
        .and_then(|eq| eq.equipment.by_id(0x70))
        .expect("cargo")
        .kind
    {
        EquipKind::Cargo(cargo) => assert_eq!(cargo.count, 2),
        _ => panic!("a cargo stack"),
    }
    let ship = c
        .world
        .get(other)
        .and_then(|o| o.as_ship())
        .expect("a ship");
    assert_eq!(ship.bay_door_counter, 1);
    assert_eq!(c.r.open_bays.get(&OTHER).map(|b| b.1), Some(1));
    assert!(c.r.unported.is_empty(), "{:?}", c.r.unported);
}

#[test]
fn another_ships_switches_are_the_servers() {
    let mut c = client!();
    let (other, engine) = item(&c, OTHER, |k| matches!(k, EquipKind::Engine(_)));
    let state = |c: &Client| {
        let eq = c.world.get(other).and_then(|o| o.equipped.as_deref());
        let eq = eq.expect("equipment").equipment.by_id(engine);
        let e = eq.expect("the engine");
        let cruise = matches!(&e.kind, EquipKind::Engine(e) if e.cruise_active);
        (e.is_active(), cruise)
    };
    for active in [1, 0, 1] {
        let switch = ActivateEquip {
            object_id: OTHER,
            equip_id: engine,
            active,
        };
        common(&mut c, switch);
        assert_eq!(state(&c), (active != 0, false));
    }
    for active in [1, 0] {
        let cruise = ActivateCruise {
            object_id: OTHER,
            active,
            field_05: 0,
        };
        common(&mut c, cruise);
        assert_eq!(state(&c), (true, active != 0));
    }
    assert!(
        c.r.unported_effects.is_empty(),
        "{:?}",
        c.r.unported_effects
    );
}

/// PT116: a create carries a mission's mark from before the client knew
/// the object (`bMarkedBy`): it joins the watch list, one without does not.
#[test]
fn a_marked_create_joins_the_watch_list() {
    let mut c = client!();
    let archetypes = &c.world.data().archetypes;
    let station = archetypes.large_to_small(create_id(b"smallstation1"));
    let fighter = archetypes.large_to_small(create_id(b"ge_fighter"));
    let (_, container) = c.archetype(|k| matches!(k, EquipmentKind::LootCrate));
    let (_, contents) = c.archetype(|k| matches!(k, EquipmentKind::Mine { .. }));
    let object = |obj_id, archetype, x| CreateObject {
        obj_id,
        archetype,
        position: [x, 0.0, 0.0],
        orientation: [0x80, 0x80, 0x80, 0xff],
        hull: 0xff,
        ..CreateObject::default()
    };
    for (n, marked) in [(0, true), (1, false)] {
        let x = 40_000.0 + 10_000.0 * n as f32;
        c.deliver(CreateSolar {
            object: object(0x300 + n, station, x),
            marked_by: u8::from(marked),
            ..CreateSolar::default()
        });
        c.deliver(CreateShip {
            object: object(0x310 + n, fighter, -x),
            marked_by: marked,
            ..CreateShip::default()
        });
        c.deliver(CreateLoot {
            owner_id: OTHER,
            kind: 0,
            loot: vec![LootRecord {
                loot_id: 0x320 + n,
                contents,
                contents_hit_points: 1.0,
                units: 1,
                container,
                hit_points: 5.0,
                name_override: 0,
                position: [0.0, x, 0.0],
                velocity: [0.0; 3],
                orientation: [1.0, 0.0, 0.0, 0.0],
                marked_by: u8::from(marked),
                temporary: 0,
            }],
        });
    }
    let all = [0x300, 0x301, 0x310, 0x311, 0x320, 0x321];
    assert!(all.iter().all(|&id| c.r.objects.find(id, 0).is_some()));
    assert_eq!(c.r.objects.watch_list, [0x300, 0x310, 0x320]);
    assert!(c.r.objects.watch_listed.iter().eq(&[0x300, 0x310, 0x320]));
}

/// PT170: the server sends a player's name with the player's ship, and of
/// an NPC's pilot the name's format string alone. The client prints it as
/// the display name, cut to 23 characters, which the HUD's rows and
/// captions show.
#[test]
fn an_npc_pilots_name_is_printed() {
    let mut c = client!();
    let mut catalog = TextCatalog::new();
    let text = "Hawkins of the Far Reaches".encode_utf16().collect();
    catalog.add_string(77, text).unwrap();
    let mut catalogs = TextCatalogs::new();
    catalogs.register(Some(catalog));
    c.r.catalogs = Some(std::rc::Rc::new(catalogs));
    let archetypes = &c.world.data().archetypes;
    let fighter = archetypes.large_to_small(create_id(b"ge_fighter"));
    let name = |ids| FmtStr::new(ids).flatten().unwrap();
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let ship = |n: u32, x| CreateObject {
        obj_id: 0x310 + n,
        archetype: fighter,
        position: [x, 0.0, 0.0],
        orientation: [0x80, 0x80, 0x80, 0xff],
        hull: 0xff,
        vibe_group_id: 900 + n,
        ..CreateObject::default()
    };
    c.deliver(CreateShip {
        object: ship(0, 40_000.0),
        names: (name(0), name(77)),
        ..CreateShip::default()
    });
    c.deliver(CreateShip {
        object: ship(1, 50_000.0),
        owner: Some(CreateShipOwner {
            player: 2,
            display_name: wide("Trent"),
            ..CreateShipOwner::default()
        }),
        ..CreateShip::default()
    });
    let mut shown = |vibe| c.world.vibes().0.name(vibe).expect("the vibe").2;
    assert_eq!(shown(900), wide("Hawkins of the Far Reac"));
    assert_eq!(shown(901), wide("Trent"));
}
