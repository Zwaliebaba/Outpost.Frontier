//! What the client's update of the player's own objects leaves to the
//! server in single player, end to end, on the original data (`outdir/`,
//! decision O15): the tractor's arm that holds its loot long enough says so
//! in the ship's equipment pass, which only the client's frame runs
//! (`game_app::space_frame::simulate`); the server's tractor wrapper
//! (`SrvTractor::notify`) hears it from the shared ship and takes the loot
//! into the hold.

#[path = "support/flight.rs"]
mod flight;

use std::cell::RefCell;

use flight::{AT, Flight};
use game_app::objects::ClientObjectKind;
use game_app::session::Session;
use game_logic::events::ControllerMessage;
use game_sim::equip::{EquipKind, types};
use game_sim::object::World;
use game_sim::object::world::LootSpawn;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};

thread_local! {
    /// `LootAcquired` (loot, ship, count) as the bus delivers it, once for
    /// each controller.
    static ACQUIRED: RefCell<Vec<(u32, u32, i32)>> = const { RefCell::new(Vec::new()) };
}

#[test]
fn the_players_tractor_takes_loot_into_the_hold() {
    let Some(mut f) = Flight::start("player-tractor", AT) else {
        return;
    };
    let food = create_id(b"commodity_luxury_food");
    let cx = f.session.host().cx();
    let loot = LootSpawn {
        archetype: create_id(b"lootcrate_red"),
        contents: food,
        units: 5,
        contents_hit_pts: 100.0,
        position: Vector::new(AT.x, AT.y, AT.z + 50.0),
        hit_pts: -1.0,
        orientation: Matrix::IDENTITY,
        ..LootSpawn::default()
    };
    let loot = cx.world.spawn_loot(f.he01, &loot).expect("the loot");
    let _ = cx.logic.objects.entry(cx.world, loot);
    let loot_id = f.register(loot, ClientObjectKind::Loot);
    f.session.host().logic.deliver_hook = Some(|_, _, _, message| {
        if let ControllerMessage::LootAcquired {
            loot, ship, count, ..
        } = message
        {
            ACQUIRED.with(|a| a.borrow_mut().push((*loot, *ship, *count)));
        }
    });

    let ship = f.ship;
    let held = |w: &World| {
        let eq = w.get(ship).and_then(|o| o.equipped.as_deref()).unwrap();
        eq.equipment.iter().filter(|e| e.arch_id == food).count()
    };
    let world = f.session.world();
    assert_eq!(held(world), 0);
    let eq = world.get(ship).and_then(|o| o.equipped.as_deref()).unwrap();
    let tractor = eq.equipment.first(types::TRACTOR).expect("a tractor").id;
    assert_eq!(
        world.tractor_add_target(ship, tractor, loot),
        game_sim::equip::misc::TractorFailure::Ok
    );
    let mut frames = 0;
    while held(f.session.world_ref()) == 0 && frames < 600 {
        frames += 1;
        f.frame();
    }
    let stacks = held(f.session.world_ref());
    assert_eq!(stacks, 1, "the food is in the hold after {frames} frames");
    // Taken once: all of it in one stack, one message.
    for _ in 0..30 {
        f.frame();
    }
    let world = f.session.world_ref();
    let eq = world.get(ship).and_then(|o| o.equipped.as_deref()).unwrap();
    let units = eq.equipment.iter().filter(|e| e.arch_id == food);
    let units: Vec<u32> = units
        .map(|e| match &e.kind {
            EquipKind::Cargo(c) => c.count,
            _ => 0,
        })
        .collect();
    assert_eq!(units, [5]);
    let mut acquired = ACQUIRED.with(|a| a.borrow().clone());
    acquired.dedup();
    let ship_id = f.link.receiver.player.character_id;
    assert_eq!(acquired, [(loot_id, ship_id, 5)]);
}
