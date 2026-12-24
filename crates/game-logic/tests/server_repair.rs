//! An NPC uses the repair kits and shield batteries of its hold (PT177):
//! `RepairManager` (`Common/common_repairmanager.cpp`) in the behaviour
//! tick of a multiplayer server's frames over the original data
//! (`outdir/`), down to `EqObj::slot_58`. The ship is King's of Mission 1
//! (`MSN01a_King`, ten of each), the pilot `repair_fighter_both`'s.

use std::path::Path;
use std::sync::Arc;

use game_logic::api::ai::{self, Op, SetPersonalityParams};
use game_logic::api::space_obj::{self, ShipInfo};
use game_logic::cargo::use_shield_batteries;
use game_logic::server::{CreateParams, Cx, Logic, RecordingSink};
use game_logic::world;
use game_sim::ai::personality::{Personality, Repair};
use game_sim::ai::state_graph::GraphType;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::shield::Shield;
use game_sim::equip::{EquipKind, Fate, types};
use game_sim::object::damage::{CAUSE_GUN, DamageList};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn he01() -> u32 {
    create_id(b"he01")
}

/// he01 on a multiplayer server with a player's ship parked in it, so that
/// its frames step the physics.
fn setup() -> Option<(World, Logic)> {
    setup_with(WorldConfig::default())
}

fn setup_with(world_config: WorldConfig) -> Option<(World, Logic)> {
    let outdir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let Some(config) = DataConfig::read(&Host::new(outdir.clone()), b"OutpostFrontier.ini") else {
        println!("outdir/ is missing: nothing was repaired");
        return None;
    };
    let mut data = GameData::new();
    data.load(&Host::new(outdir.join("data")), &config, None);
    let mut world =
        World::new(Arc::new(data), world_config).with_assets(Assets::new(outdir.join("data")));
    let mut logic = Logic::new(Box::new(RecordingSink::default()), 4, true);
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    world::load(&mut cx, he01());
    let mut spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(4400.0, 600.0, -50000.0),
        Matrix::IDENTITY,
    );
    spawn.owner_player = 1;
    let ship = cx.world.spawn_ship(he01(), &spawn).expect("a ship");
    let ship_id = cx.world.get(ship).unwrap().simple.id;
    let slot = cx.logic.players.get_mut(1).unwrap();
    slot.client_id = 1;
    slot.system_id = he01();
    slot.ship_object_id = ship_id;
    world::add_player(&mut cx, he01(), 1);
    Some((world, logic))
}

/// King's ship, with the manager a pilot's personality gives it.
fn king(cx: &mut Cx<'_>, repair: Repair) -> ObjHandle {
    let controller = neuron_server::controller::create(
        cx,
        b"Content.dll",
        b"GameSupport",
        &CreateParams::None,
        neuron_server::controller::Priority::Highest,
    )
    .0;
    let info = ShipInfo::new(
        controller,
        he01(),
        create_id(b"he_fighter"),
        create_id(b"MSN01a_King"),
        Vector::new(4400.0, 600.0, -51000.0),
        Matrix::IDENTITY,
    );
    let id = space_obj::create(cx, &info).expect("the ship is made");
    let h = cx.world.find(id).unwrap();
    let graph = cx
        .world
        .data()
        .state_graphs
        .find(b"FIGHTER", GraphType::Leader);
    let op = SetPersonalityParams {
        state_graph: graph,
        set_personality: true,
        personality: Personality {
            repair,
            ..Personality::default()
        },
        ..SetPersonalityParams::default()
    };
    let op = ai::BaseOp::new(Op::SetPersonalityParams(Box::new(op)));
    assert_eq!(ai::submit_state(cx, id, &op), ai::OpRType::SUCCESS);
    h
}

fn count(cx: &Cx<'_>, h: ObjHandle, item: &[u8]) -> u32 {
    let eq = cx.world.get(h).unwrap().equipped.as_deref().unwrap();
    eq.equipment
        .traverse(types::CARGO, false)
        .into_iter()
        .filter_map(|s| eq.equipment.get(s))
        .filter(|e| e.arch_id == create_id(item))
        .map(|e| match &e.kind {
            EquipKind::Cargo(c) => c.count,
            _ => 0,
        })
        .sum()
}

fn frame(cx: &mut Cx<'_>) {
    const FRAME: f32 = 1.0 / 30.0;
    world::physics_update(cx, FRAME);
    cx.world.update_global_time(f64::from(FRAME));
}

/// The pilots of the story, `repair_fighter_both` (`pilots_story.ini`).
const STORY: Repair = Repair {
    shield_pre_delay: 0.2,
    shield_at_damage_percent: 0.2,
    shield_post_delay: 5.0,
    hull_pre_delay: 0.2,
    hull_at_damage_percent: 0.2,
    hull_post_delay: 1.5,
};

#[test]
fn an_npc_repairs_its_hull_with_the_kits_of_its_hold() {
    let Some((mut world, mut logic)) = setup() else {
        return;
    };
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    let h = king(&mut cx, STORY);
    let kits = |cx: &Cx<'_>| count(cx, h, b"ge_s_repair_01");
    assert_eq!((kits(&cx), count(&cx, h, b"ge_s_battery_01")), (10, 10));
    let per_kit = cx.world.data().archetypes.equipment[&create_id(b"ge_s_repair_01")]
        .root
        .hit_pts;
    let max = cx.world.get(h).unwrap().simple.max_hit_pts;
    let hull = |cx: &Cx<'_>| cx.world.get(h).unwrap().simple.hit_pts;

    // Above a fifth of the hull nothing is used.
    cx.world.get_mut(h).unwrap().simple.hit_pts = max * 0.25;
    for _ in 0..60 {
        frame(&mut cx);
    }
    assert_eq!((kits(&cx), hull(&cx)), (10, max * 0.25));

    // Below it a kit every 0.2 s + 1.5 s, until the hull is above again.
    let low = max * 0.05;
    cx.world.get_mut(h).unwrap().simple.hit_pts = low;
    let mut uses = Vec::new();
    let mut before = 10;
    for f in 1..=300 {
        frame(&mut cx);
        if kits(&cx) != before {
            assert_eq!(kits(&cx), before - 1, "one at a time");
            before -= 1;
            uses.push(f);
        }
    }
    let needed =
        ((f64::from(max) * 0.2 - f64::from(low)) / f64::from(per_kit)).floor() as usize + 1;
    assert_eq!(uses.len(), needed, "{uses:?}, {per_kit} a kit, hull {max}");
    let mended = f64::from(low) + needed as f64 * f64::from(per_kit);
    assert!((f64::from(hull(&cx)) - mended).abs() < 0.01);
    assert!((6..=8).contains(&uses[0]), "0.2 s after the hit: {uses:?}");
    for pair in uses.windows(2) {
        assert!((51..=54).contains(&(pair[1] - pair[0])), "{uses:?}");
    }
}

#[test]
fn an_npc_charges_its_shield_with_the_batteries_of_its_hold() {
    let Some((mut world, mut logic)) = setup() else {
        return;
    };
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    let h = king(&mut cx, STORY);
    frame(&mut cx);
    let shield = |cx: &mut Cx<'_>, set: Option<f32>| {
        let eq = cx
            .world
            .get_mut(h)
            .unwrap()
            .equipped
            .as_deref_mut()
            .unwrap();
        let slot = eq.equipment.find_first(types::SHIELD).expect("a shield");
        let EquipKind::Shield(s) = &mut eq.equipment.get_mut(slot).unwrap().kind else {
            panic!("no shield");
        };
        if let Some(part) = set {
            s.hit_pts = s.max_hit_pts * part;
        }
        s.hit_pts / s.max_hit_pts
    };
    shield(&mut cx, Some(0.1));
    for _ in 0..10 {
        frame(&mut cx);
    }
    assert_eq!(count(&cx, h, b"ge_s_battery_01"), 9);
    assert_eq!(count(&cx, h, b"ge_s_repair_01"), 10);
    assert!(shield(&mut cx, None) > 0.1);
}

/// The ship's shield.
fn shield(cx: &Cx<'_>, h: ObjHandle) -> (u16, Shield) {
    let eq = cx.world.get(h).unwrap().equipped.as_deref().unwrap();
    let slot = eq.equipment.find_first(types::SHIELD).expect("a shield");
    let item = eq.equipment.get(slot).unwrap();
    match &item.kind {
        EquipKind::Shield(s) => (item.id, s.clone()),
        _ => panic!("no shield"),
    }
}

/// Shoots the ship's shield down.
fn break_shield(cx: &mut Cx<'_>, h: ObjHandle) {
    let (id, before) = shield(cx, h);
    assert!(before.online);
    let mut list = DamageList::new(CAUSE_GUN, 0, 0);
    list.add_damage_entry(id, 0.0, Fate::None);
    let mut hooks = world::Hooks {
        logic: &mut *cx.logic,
    };
    cx.world.apply_damage_list_hooked(h, &list, &mut hooks);
    let (_, down) = shield(cx, h);
    assert!(!down.online && down.offline_rebuild_time > 5.0);
}

/// PT214: a battery ends the wait of a shield that is down
/// (`CEShield::ShieldBatteryBoost`), on a server and in single player.
#[test]
fn a_battery_brings_a_broken_shield_back_at_once() {
    for single_player in [false, true] {
        let config = WorldConfig {
            single_player,
            ..WorldConfig::default()
        };
        let Some((mut world, mut logic)) = setup_with(config) else {
            return;
        };
        let mut cx = Cx {
            world: &mut world,
            logic: &mut logic,
        };
        let h = king(&mut cx, STORY);
        break_shield(&mut cx, h);
        let (_, s) = shield(&cx, h);
        let threshold = s.max_hit_pts * s.offline_threshold;
        // Below its threshold it stays down.
        assert_eq!(use_shield_batteries(&mut cx, h, threshold * 0.5, 1), 1);
        let (_, s) = shield(&cx, h);
        assert!(!s.online && s.hit_pts > 0.0);
        assert_eq!(use_shield_batteries(&mut cx, h, threshold, 1), 1);
        let (_, s) = shield(&cx, h);
        assert!(s.online, "single player {single_player}: {s:?}");
    }
}

/// PT214: so does the battery of an NPC's hold.
#[test]
fn an_npc_brings_its_broken_shield_back_with_a_battery() {
    let Some((mut world, mut logic)) = setup() else {
        return;
    };
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    let h = king(&mut cx, STORY);
    frame(&mut cx);
    break_shield(&mut cx, h);
    let mut back = None;
    for f in 1..=150 {
        frame(&mut cx);
        if back.is_none() && shield(&cx, h).1.online {
            back = Some(f);
        }
    }
    println!("{back:?} {:?}", shield(&cx, h).1);
    assert_eq!(count(&cx, h, b"ge_s_battery_01"), 9);
    // 0.2 s after the hit, long before its rebuild time.
    assert!(back.is_some_and(|f| f <= 8), "{back:?}");
}
