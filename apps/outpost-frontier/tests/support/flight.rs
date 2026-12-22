//! A flight in single player on the original data (`outdir/`, decision O15):
//! the in-process server, the client's link and the player's ship in empty
//! space of he01, stepped as the client's frame does.

use std::path::PathBuf;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{LocalClientEnd, Session, tick_local_server};
use game_app::space_frame::{FrameHits, LocalPlayer, simulate};
use game_logic::selection::load_world_state;
use game_logic::startup::LocalStartupInfo;
use game_logic::{ship as server_ship, world as server_world};
use game_sim::object::ObjHandle;
use game_sim::object::world::ShipSpawn;
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};
use outpost_frontier::local_server::{LocalSession, RealClock, start_local_server};

pub const FRAME: f32 = 1.0 / 30.0;

/// The player's connection (the loopback's first).
pub const PLAYER: u32 = 1;

/// Empty space in he01.
pub const AT: Vector = Vector::new(15000.0, 3000.0, -25000.0);

/// The in-process server and the client's link, with the player's ship.
pub struct Flight {
    pub session: LocalSession,
    pub link: ClientLink<LocalClientEnd>,
    pub he01: u32,
    pub ship: ObjHandle,
    pub hits: FrameHits,
    user: PathBuf,
}

impl Flight {
    /// The player's ship at `at` in he01, at rest; `None` without `outdir/`.
    pub fn start(name: &str, at: Vector) -> Option<Self> {
        let outdir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
        if !outdir.join("OutpostFrontier.ini").exists() {
            println!("outdir/ is missing: no flight");
            return None;
        }
        let state = std::fs::read(outdir.join("data/initialworld.ini")).expect("the world state");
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
        // The world state a new game starts from.
        let mut reader = IniReader::new();
        reader.open_memory(&state);
        load_world_state(&mut cx, &mut reader);
        server_world::load(&mut cx, he01);
        let mut spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            at,
            Matrix::IDENTITY,
        );
        spawn.owner_player = PLAYER;
        let ship = cx.world.spawn_ship(he01, &spawn).expect("the ship");
        // `FClientShipGameobj::Slot170`: the client turns them on.
        cx.world.set_collisions(ship, true);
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
    pub fn register(&mut self, h: ObjHandle, kind: ClientObjectKind) -> u32 {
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
    pub fn frame(&mut self) {
        let link = &mut self.link;
        tick_local_server(Some(&mut self.session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
        let objects = &link.receiver.objects;
        let world = self.session.world();
        let player = LocalPlayer {
            connection: PLAYER,
            ship: link.receiver.player.character_id,
            ..LocalPlayer::default()
        };
        let sent = simulate(world, objects, self.he01, player, FRAME, &mut self.hits);
        self.session.serve_world_requests();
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
