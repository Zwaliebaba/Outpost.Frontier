//! What the client's update of the player's own objects leaves to the
//! server in single player, end to end, on the original data (`outdir/`,
//! decision O15): the tractor's arm that holds its loot long enough says so
//! in the ship's equipment pass, which only the client's frame runs
//! (`game_app::space_frame::simulate`); the server's tractor wrapper
//! (`SrvTractor::notify`) hears it from the shared ship and takes the loot
//! into the hold.

use std::cell::RefCell;
use std::path::PathBuf;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{LocalClientEnd, Session, tick_local_server};
use game_app::space_frame::{FrameHits, simulate};
use game_logic::events::ControllerMessage;
use game_logic::startup::LocalStartupInfo;
use game_logic::{ship as server_ship, world as server_world};
use game_sim::equip::{EquipKind, types};
use game_sim::object::world::{LootSpawn, ShipSpawn};
use game_sim::object::{ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use outpost_frontier::local_server::{LocalSession, RealClock, start_local_server};

thread_local! {
    /// `LootAcquired` (loot, ship, count) as the bus delivers it, once for
    /// each controller.
    static ACQUIRED: RefCell<Vec<(u32, u32, i32)>> = const { RefCell::new(Vec::new()) };
}

const FRAME: f32 = 1.0 / 30.0;

/// The player's connection (the loopback's first).
const PLAYER: u32 = 1;

/// Where the player's ship is: empty space in he01.
const AT: Vector = Vector::new(15000.0, 3000.0, -25000.0);

/// The in-process server and the client's link, with the player's ship.
struct Flight {
    session: LocalSession,
    link: ClientLink<LocalClientEnd>,
    he01: u32,
    ship: ObjHandle,
    hits: FrameHits,
    user: PathBuf,
}

impl Flight {
    fn start(name: &str) -> Option<Self> {
        let outdir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
        if !outdir.join("OutpostFrontier.ini").exists() {
            println!("outdir/ is missing: no flight");
            return None;
        }
        let user = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
        let info = LocalStartupInfo {
            install_dir: outdir,
            user_data: user.clone(),
            seed: 0x4f52_4143,
        };
        let (mut session, client) =
            start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
        let mut link = ClientLink::new(client, ClientReceiver::new(false));
        for _ in 0..2 {
            tick_local_server(Some(&mut session), false, FRAME, |s| {
                link.deliver_all(Some(s.world()));
            });
        }
        let he01 = create_id(b"he01");
        let host = session.host();
        let _ = host.world.load_system_solars(he01);
        let mut cx = host.cx();
        server_world::load(&mut cx, he01);
        let mut spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            AT,
            Matrix::IDENTITY,
        );
        spawn.owner_player = PLAYER;
        let ship = cx.world.spawn_ship(he01, &spawn).expect("the ship");
        let ship_id = cx.world.get(ship).unwrap().simple.id;
        {
            let slot = cx.logic.players.get_mut(PLAYER).expect("the player's slot");
            slot.client_id = PLAYER;
            slot.system_id = he01;
            slot.ship_object_id = ship_id;
        }
        server_world::add_player(&mut cx, he01, PLAYER);
        server_ship::rebuild_server_equip(&mut cx, ship);
        link.receiver.player.character_id = ship_id;
        let mut flight = Self {
            session,
            link,
            he01,
            ship,
            hits: FrameHits::default(),
            user,
        };
        flight.register(ship, ClientObjectKind::Ship);
        Some(flight)
    }

    /// The client's record of the shared object `h`; its id.
    fn register(&mut self, h: ObjHandle, kind: ClientObjectKind) -> u32 {
        let world = &self.session.host().world;
        let o = world.get(h).unwrap();
        let object = ClientObject {
            id: o.simple.id,
            kind,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        let id = object.id;
        let _ = self.link.receiver.objects.register(object, world);
        id
    }

    /// The server's tick, then the client's update and physics.
    fn frame(&mut self) {
        let link = &mut self.link;
        tick_local_server(Some(&mut self.session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
        let objects = &link.receiver.objects;
        let world = self.session.world();
        let sent = simulate(world, objects, self.he01, PLAYER, FRAME, &mut self.hits);
        for message in sent {
            assert!(link.send(message));
        }
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.user);
    }
}

#[test]
fn the_players_tractor_takes_loot_into_the_hold() {
    let Some(mut f) = Flight::start("player-tractor") else {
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
