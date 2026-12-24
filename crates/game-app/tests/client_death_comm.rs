//! A ship's `death_comm` fuse lit on the single-player client over the
//! original data (`outdir/`, decision O15; D2031): `FClientShipGameobj::
//! Slot1c0` tells a formation follower that is the player's ship
//! (`IBehaviorManager` slot 0 with 7 and the leader's id), whose manager
//! then hides its formation leader (`SuppressCurrentLeader`), and makes the
//! player let go of the ship as his target (PT183).
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::client_fuse::{ClientFuseDb, ClientFuses, FuseCx, FuseMessage};
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_effects::SpaceEffects;
use game_sim::ai::state_graph::GraphType;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::protocol::to_client::BurnFuse;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn a_leaders_death_comm_reaches_the_following_players_manager() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let fuse_db = ClientFuseDb::load_all(&source, &data.fuse_files);
    let death_comm = create_id(b"death_comm");
    assert!(
        fuse_db.find(death_comm).is_some(),
        "the client's death_comm"
    );
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    let spawn = |at: f32| {
        ShipSpawn::new(
            create_id(b"ge_fighter"),
            create_id(b"msn_playerloadout"),
            Vector::new(at, 0.0, 0.0),
            Matrix::IDENTITY,
        )
    };
    let leader = world.spawn_ship(system, &spawn(0.0)).expect("the leader");
    let player = world.spawn_ship(system, &spawn(200.0)).expect("the player");
    let leader_id = world.get(leader).expect("leader").simple.id;
    world
        .get_mut(player)
        .and_then(|o| o.as_ship_mut())
        .expect("player")
        .is_player = true;
    world
        .get_mut(leader)
        .and_then(|o| o.as_ship_mut())
        .expect("leader")
        .formation_followers
        .push(Some(player));
    let graph = world.data().state_graphs.find(b"Player", GraphType::Leader);
    assert!(world.create_behavior_interface(player, graph));
    let suppressed = |w: &World| {
        w.behavior_manager(player)
            .expect("the player's manager")
            .state
            .sys
            .formation
            .leader_suppressed
    };
    assert!(!suppressed(&world));

    // The player has the leader targeted (PT183).
    let targeted = game_app::player_target::set_target(&mut world, player, Some(leader), 0);
    assert_eq!(targeted.map(|p| p.target_id), Some(leader_id));

    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id: leader_id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"ge_fighter"),
            handle: Some(leader),
            remote_physics: false,
        },
        &world,
    );
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut flashes = game_app::camera_particles::CameraFlashes::default();
    let mut fuses = ClientFuses::default();
    let mut cx = FuseCx {
        world: &mut world,
        objects: &objects,
        effects: &mut effects,
        db: &effects_db,
        fx: &mut fx,
        options: SpawnOptions {
            effects: false,
            particles: false,
        },
        rng: &mut rng,
        flashes: &mut flashes,
        camera: None,
    };
    let message = FuseMessage {
        key,
        info: BurnFuse {
            source_id: leader_id,
            object_id: leader_id,
            fuse_id: death_comm,
            sub_obj_id: 0,
            at_t: 0.0,
            lifetime: -1.0,
            lit: 1,
        },
    };
    fuses.receive(&fuse_db, &message, &mut cx);
    assert!(
        suppressed(cx.world),
        "the player's manager hides its leader (event 7 with another id)"
    );

    // The end of `Slot1c0`: he lets go of it, once, and of no other ship.
    let let_go = game_app::client_fuse::let_go_of_the_dying;
    assert_eq!(fuses.dying, [leader]);
    assert_eq!(let_go(&mut world, player, &[player]), None);
    let packet = let_go(&mut world, player, &fuses.dying).expect("the packet");
    assert_eq!((packet.target_id, packet.sub_obj_id), (0, 0));
    let target = world.get(player).and_then(|o| o.as_ship()).expect("ship");
    assert_eq!(target.target, None);
    assert_eq!(let_go(&mut world, player, &fuses.dying), None);
}
