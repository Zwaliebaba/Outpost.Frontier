//! PT145 end to end: in single player a ship that is cleared to dock at
//! `he01_01`'s ring lights its red docking lights on the client, and loses
//! them when it is waved off, on the original data (`outdir/`, decision
//! O15). The answer is Content's (`pub::SpaceObj::Dock`, whose
//! `ActivateEquipment` switches the lights in the world the client shares);
//! `CliEquipLightInit` draws from the one `rand()` inside it, as the
//! reference's wrapper does.

use std::path::PathBuf;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{Session, tick_local_server};
use game_logic::api::space_obj::{self, ShipInfo};
use game_logic::server::CreateParams;
use game_logic::startup::LocalStartupInfo;
use game_logic::world as server_world;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;
use outpost_frontier::local_server::{RealClock, start_local_server};

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn a_ship_cleared_to_dock_lights_its_docking_lights() {
    if !outdir().join("OutpostFrontier.ini").exists() {
        println!("outdir/ is missing: nothing to dock at");
        return;
    }
    let user = std::env::temp_dir().join(format!("outpost-docking-{}", std::process::id()));
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let (mut session, client) =
        start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
    let mut link = ClientLink::new(client, ClientReceiver::new(false));
    for _ in 0..2 {
        tick_local_server(Some(&mut session), false, 1.0 / 30.0, |s| {
            link.deliver_all(Some(s.world()));
        });
    }

    let he01 = create_id(b"he01");
    let ring_id = create_id(b"Dock_Ring_he01_01");
    let host = session.host();
    let _ = host.world.load_system_solars(he01);
    let mut cx = host.cx();
    server_world::load(&mut cx, he01);
    let ring = cx.world.find(ring_id).expect("the ring");
    let at = cx.world.get(ring).unwrap().engine.position;
    let archetype = create_id(b"he_fighter");
    // Made as Content makes its ships, for a controller that owns them.
    let controller = neuron_server::controller::create(
        &mut cx,
        b"Content.dll",
        b"GameSupport",
        &CreateParams::None,
        neuron_server::controller::Priority::Highest,
    )
    .0;
    let info = ShipInfo::new(
        controller,
        he01,
        archetype,
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(at.x, at.y, at.z - 3000.0),
        Matrix::IDENTITY,
    );
    let id = space_obj::create(&mut cx, &info).expect("the ship");
    let ship = cx.world.find(id).expect("in the world");

    let objects = &mut link.receiver.objects;
    objects.rand.link(&cx.world.rng().share());
    let object = ClientObject {
        id,
        kind: ClientObjectKind::Ship,
        archetype,
        handle: Some(ship),
        remote_physics: false,
    };
    let key = objects.register(object, &*cx.world);
    assert_eq!(objects.activate_lights(cx.world, ship, key), 5);

    // The answers: wait (3), proceed (4), then another (5, waved off).
    for (response, port, lights) in [(3, 0, 7), (5, -1, 5), (4, 0, 7), (5, -1, 5)] {
        cx.world.rng().seed(77);
        let mut expected = CrtRand::with_seed(77);
        let before = objects.light_seeds[&key].len();
        let _ = space_obj::dock(&mut cx, id, ring_id, port, response);
        objects.follow_lights(cx.world);
        let seeds = &objects.light_seeds[&key];
        assert_eq!(seeds.len(), lights, "after the answer {response}");
        for seed in seeds.iter().skip(before) {
            assert_eq!(seed.period_rand, expected.rand());
            assert_eq!(seed.phase_rand, expected.rand());
        }
        assert_eq!(*cx.world.rng(), expected, "two draws a light, no others");
    }
    drop(session);
    let _ = std::fs::remove_dir_all(user);
}
