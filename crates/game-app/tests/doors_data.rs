//! The doors' sounds over the original data (PT108): the docking ring's,
//! the jump gate's and a ship's bay doors', as the client's object hears its
//! doors start to open and to close (`FClientSolarGameobj::notify`,
//! `FClientShipGameobj::notify`); and the glow rings of an opening jump gate
//! (`FJumpGateEffect`, D1425).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::cli_arch::CliArchDb;
use game_app::doors::GateRings;
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::equip_fx::EquipFxCx;
use game_app::fx_host::{Hosts, RecordingSounds};
use game_app::jump::{JumpEffectDesc, load_jump_effects};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_effects::SpaceEffects;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, SolarSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_client::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

const DT: f32 = 1.0 / 30.0;

/// A particle system that makes every effect.
#[derive(Default)]
struct Particles(usize);

impl ParticleHost for Particles {
    fn create(&mut self, _: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        self.0 += 1;
        Ok(FxHandle(self.0))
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

/// A single-player world with he01, and what the client keeps beside it.
struct Fixture {
    world: World,
    system: u32,
    db: EffectArchDb,
    cli: CliArchDb,
    objects: ClientObjects,
    effects: SpaceEffects,
    fx: Hosts<Particles, RecordingSounds>,
    descs: Vec<JumpEffectDesc>,
    rings: GateRings,
}

/// The sounds of the data the tests listen for.
const SOUNDS: [&[u8]; 6] = [
    b"ring_open_sound",
    b"ring_close_sound",
    b"gate_open_sound",
    b"gate_close_sound",
    b"cargo_doors_open",
    b"cargo_doors_close",
];

impl Fixture {
    /// `None` without the data.
    fn new() -> Option<Self> {
        let root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
        let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
        let data_root = Host::new(root.join("data"));
        let mut data = GameData::new();
        data.load(&data_root, &config, None);
        let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
        let cli = CliArchDb::from_config(&data_root, &config);
        let descs = load_jump_effects(&data_root, b"fx\\jumpeffect.ini");
        let wc = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
        let system = create_id(b"he01");
        world.load_system(system);
        Some(Self {
            world,
            system,
            db,
            cli,
            objects: ClientObjects::default(),
            effects: SpaceEffects::default(),
            fx: Hosts {
                particles: Particles::default(),
                sounds: RecordingSounds {
                    known: SOUNDS.iter().map(|s| create_id(s)).collect(),
                    ..RecordingSounds::default()
                },
            },
            descs,
            rings: GateRings::default(),
        })
    }

    fn register(&mut self, h: ObjHandle, kind: ClientObjectKind) {
        let o = self.world.get(h).expect("the object");
        let object = ClientObject {
            id: o.simple.id,
            kind,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        self.objects.register(object, &self.world);
    }

    fn solar(&mut self, archetype: &[u8], destination: u32) -> ObjHandle {
        let spawn = SolarSpawn {
            archetype: create_id(archetype),
            nickname: create_id(b"test_doors"),
            position: Vector::new(0.0, 5000.0, 0.0),
            orientation: Matrix::IDENTITY,
            dest_system: destination,
            ..SolarSpawn::default()
        };
        let h = self
            .world
            .spawn_solar(self.system, &spawn)
            .expect("the solar");
        self.world.set_always_update(h, true);
        self.register(h, ClientObjectKind::Solar);
        h
    }

    /// `frames` frames; the sounds started in each, by frame and name.
    fn run(&mut self, frames: u32) -> Vec<(u32, &'static str)> {
        let mut out = Vec::new();
        for frame in 0..frames {
            self.world.step(self.system, DT);
            out.extend(self.hear().into_iter().map(|s| (frame, s)));
            // The client's part of the frame (`AnimDB::Update`), which moves
            // the doors in single player.
            self.world.update_anim(DT);
        }
        out
    }

    /// The client hears what the doors said, then its gates' rings update.
    fn hear(&mut self) -> Vec<&'static str> {
        let notices = self.world.take_door_notices();
        self.fx.sounds.calls.clear();
        let mut voices = Vec::new();
        let mut cx = EquipFxCx {
            world: &self.world,
            objects: &self.objects,
            effects: &mut self.effects,
            db: &self.db,
            cli: &self.cli,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            fx: &mut self.fx,
            dt: DT,
            player_id: 0,
            voices: &mut voices,
            audio: 0,
        };
        game_app::doors::hear(&notices, &mut self.rings, &self.descs, &mut cx);
        self.rings.update(&mut cx);
        self.fx
            .sounds
            .calls
            .iter()
            .filter(|c| c.starts_with("start "))
            .map(|c| {
                SOUNDS
                    .iter()
                    .find(|s| c.contains(&format!("{:#x}", create_id(s))))
                    .map_or("another sound", |s| std::str::from_utf8(s).expect("ascii"))
            })
            .collect()
    }
}

/// A docking point of the ring that opens and closes: one sound as it
/// starts to open, one as it starts to close, on the ring.
#[test]
fn a_docking_ring_sounds_as_its_doors_move() {
    let Some(mut f) = Fixture::new() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let ring = f.solar(b"dock_ring", 0);
    assert_eq!(f.run(10), [], "nothing moves");
    let _ = f.world.activate_docking_point(ring, true, 0);
    assert_eq!(f.run(300), [(0, "ring_open_sound")]);
    let instance = f.world.get(ring).and_then(|o| o.engine.instance);
    let instance = i32::try_from(instance.expect("its instance").index()).expect("small");
    assert_eq!(f.fx.sounds.sources.last().map(|s| s.1), Some(instance));
    let _ = f.world.activate_docking_point(ring, false, 0);
    let closing = f.run(300);
    assert_eq!(
        closing.iter().map(|s| s.1).collect::<Vec<_>>(),
        ["ring_close_sound"]
    );
}

/// The jump gate: the opening sound at once, the closing sound 5 seconds
/// after the gate is told to close, when its leaves start to move.
#[test]
fn a_jump_gate_sounds_as_it_opens_and_closes() {
    let Some(mut f) = Fixture::new() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let gate = f.solar(b"jumpgate", create_id(b"he02"));
    assert_eq!(f.world.activate_gate(gate, true), Some(true));
    assert_eq!(f.run(400), [(0, "gate_open_sound")]);
    assert_eq!(f.world.activate_gate(gate, false), Some(true));
    let closing = f.run(600);
    assert_eq!(closing.len(), 1, "{closing:?}");
    assert_eq!(closing[0].1, "gate_close_sound");
    assert!((149..=152).contains(&closing[0].0), "{closing:?}");
}

/// A ship's bay doors: a sound as they start to open and to close, none for
/// a second request while they are open.
#[test]
fn a_ships_bay_doors_sound() {
    let Some(mut f) = Fixture::new() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(0.0, 5000.0, 0.0),
        Matrix::IDENTITY,
    );
    let ship = f.world.spawn_ship(f.system, &spawn).expect("the ship");
    f.register(ship, ClientObjectKind::Ship);
    let _ = f.world.take_door_notices();
    f.world.open_bay(ship);
    assert_eq!(f.hear(), ["cargo_doors_open"]);
    f.world.open_bay(ship);
    assert!(f.hear().is_empty());
    f.world.close_bay(ship);
    assert!(f.hear().is_empty(), "one request is left");
    f.world.close_bay(ship);
    assert_eq!(f.hear(), ["cargo_doors_close"]);
}

/// The gate's four glow rings start 3 seconds after it starts to open
/// (`glow_create_time`), at its hardpoints and on its instance, and go when
/// it is closed. A gate that starts to close before that gets none.
#[test]
fn an_opening_jump_gate_gets_its_glow_rings() {
    let Some(mut f) = Fixture::new() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let default = f
        .descs
        .iter()
        .find(|d| d.nickname == create_id(b"jump_effect_default"))
        .expect("the default");
    assert_eq!(default.rings.len(), 4, "four values of each key");
    assert_eq!(default.rings[3].hardpoint, b"HpFX5");
    let gate = f.solar(b"jumpgate", create_id(b"he02"));
    let instance = f.world.get(gate).and_then(|o| o.engine.instance);
    let instance = i32::try_from(instance.expect("its instance").index()).expect("small");
    // The rings on the gate, by their places.
    let rings = |f: &Fixture| -> Vec<[f32; 3]> {
        f.effects
            .particles
            .iter()
            .filter(|(_, e)| e.base.instance == instance)
            .map(|(_, e)| e.base.local.translation.to_words())
            .collect()
    };
    assert_eq!(f.rings.started(gate), None);
    f.world.activate_gate(gate, true);
    f.run(90);
    assert_eq!(f.rings.started(gate), Some(0));
    assert!(rings(&f).is_empty(), "not before 3 s");
    f.run(3);
    assert_eq!(f.rings.started(gate), Some(4));
    let places = rings(&f);
    assert_eq!(places.len(), 4);
    for hp in [b"HpFX2", b"HpFX3", b"HpFX4", b"HpFX5"] {
        let root = f.world.get(gate).and_then(|o| o.engine.instance);
        let (_, local) = f.world.find_hardpoint_ps(root, hp).expect("the hardpoint");
        assert!(places.contains(&local.translation.to_words()), "{places:?}");
    }
    // Open until the ship is through; closed about 11 s after that.
    f.world.activate_gate(gate, false);
    f.run(200);
    assert_eq!(f.rings.started(gate), Some(4), "while it closes");
    f.run(300);
    assert_eq!(f.rings.started(gate), None, "closed");
    // The effects were told to stop (`Kill`), which leaves them to run out.
    let left = f
        .effects
        .object_lists
        .values()
        .flat_map(|l| &l.nodes)
        .filter(|n| n.particle.is_some())
        .count();
    assert_eq!(left, 0, "off the gate's list");
}
