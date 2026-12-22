//! A ship inside a planet's and a sun's atmosphere on the original data
//! (`outdir/`, decision O15): the burn starts on it, the player hears its
//! lines once, and the burn ends as the ship leaves
//! (`FClientShipGameobj::update`, `client_gameobj.cpp:3135-3188`).
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::atmosphere::{AtmosphereBurns, BurnCx};
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::fx_host::{Hosts, RecordingSounds};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_effects::SpaceEffects;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{KindData, World};
use neuron_client::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A particle system whose effects never finish.
#[derive(Default)]
struct Particles {
    made: usize,
}

impl ParticleHost for Particles {
    fn create(&mut self, _: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        self.made += 1;
        Ok(FxHandle(self.made))
    }
    fn cleanup(&mut self, _: FxHandle) {}
    fn release_vis(&mut self, _: &ParticleVis) {}
    fn dispatch(&mut self, _: FxHandle, _: u32) {}
    fn finished(&mut self, _: FxHandle, _: u32) -> bool {
        false
    }
    fn set_intensity(&mut self, _: FxHandle, _: f32) {}
    fn set_lod(&mut self, _: FxHandle, _: f32) {}
    fn place(&mut self, _: FxHandle, _: &[f32; 12]) {}
    fn compose(&mut self, _: FxHandle) {}
    fn update(&mut self, _: FxHandle, _: f32) {}
    fn draw(&mut self, _: FxHandle) {}
    fn report(&mut self, _: String) {}
}

#[test]
fn a_ship_burns_in_an_atmosphere_and_the_player_hears_of_it() {
    let root = outdir();
    let source = Host::new(root.join("data"));
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing burned");
        return;
    };
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let db = EffectArchDb::from_config(&source, &config, &|_| true, &mut data.strings);
    let world_config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world =
        World::new(Arc::new(data), world_config).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    world.load_system_solars(system);

    // Just inside the outer edge of a sun's and of a planet's atmosphere.
    let mut edges = [None; 2];
    for h in world.objects_in(system) {
        let o = world.get(h).unwrap();
        let KindData::Solar(s) = &o.data else {
            continue;
        };
        let (at, range) = (o.engine.position, s.atmosphere_range);
        let kind = match o.simple.type_bits {
            b if b & 4 != 0 => 0,
            b if b & 2 != 0 => 1,
            _ => continue,
        };
        if range > 0.0 && edges[kind].is_none() {
            edges[kind] = Some(Vector::new(at.x, at.y + range * 0.99, at.z));
        }
    }
    let [sun, planet] = edges.map(|e| e.expect("he01 has a sun and a planet"));
    let far = Vector::new(0.0, 90000.0, 0.0);
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        far,
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    world.set_collisions(ship, true);
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id: world.get(ship).unwrap().simple.id,
            kind: ClientObjectKind::Ship,
            archetype: 0,
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut burns = AtmosphereBurns::default();
    let mut frame = |world: &mut World, at: Vector| {
        world.beam_object(ship, at, Matrix::IDENTITY);
        let mut voices = Vec::new();
        let mut cx = BurnCx {
            world,
            objects: &objects,
            effects: &mut effects,
            db: &db,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
        };
        burns.update(Some(ship), &mut voices, &mut cx);
        let lit = effects.with_object_list(key.watch(), |_, list| {
            list.nodes.iter().filter(|n| n.particle.is_some()).count()
        });
        (lit, voices)
    };
    let said = |line: &[u8]| vec![(create_id(b"danger"), false), (create_id(line), false)];
    assert_eq!(frame(&mut world, far), (0, vec![]));
    let entered = said(b"entering_atmosphere");
    assert_eq!(frame(&mut world, planet), (1, entered));
    assert_eq!(frame(&mut world, planet), (1, vec![]), "it burns on");
    assert_eq!(frame(&mut world, far), (0, vec![]), "and ends outside");
    let entered = said(b"entering_sun_corona");
    assert_eq!(frame(&mut world, sun), (1, entered));
    // A ship that does not collide (it lands) burns no more.
    world.set_collisions(ship, false);
    assert_eq!(frame(&mut world, sun), (0, vec![]));
}
