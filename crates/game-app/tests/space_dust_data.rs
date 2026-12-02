//! The space dust of the original data (`outdir/`, decision O15; work
//! package P5.8) in the space state's particle effects.
//!
//! - `the_dust_starts_and_places_its_effects`: in ve04 (`BR04/br04.ini`),
//!   a camera whose dust frame (60 units ahead) is at the centre of the
//!   East Leeds smog cloud finds the zone's dust (`leedsdust`, 75
//!   particles). The first update starts the zone's effect (its particle
//!   visual set) and places it, and starts the system's `Dust`; the second
//!   places the system dust at full detail (80 particles: 0.16). With the
//!   background option off, both effects go and, as the reference has no
//!   early return, start again in the same update.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};

use game_app::effect_arch::EffectArchDb;
use game_app::environment::dust::{SpaceDust, dust_zone_at};
use game_app::fx_host::{Hosts, RecordingSounds};
use game_app::space_effects::{DustFx, SpaceEffects};
use game_app::star_system::StarSystemFile;
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use neuron_client::render::effects::set::EffectId;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A particle system that makes every effect.
#[derive(Default)]
struct Particles;

impl ParticleHost for Particles {
    fn create(&mut self, _: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        Ok(FxHandle(1))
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
    fn report(&mut self, text: String) {
        panic!("unexpected report: {text}");
    }
}

#[test]
fn the_dust_starts_and_places_its_effects() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let file = StarSystemFile::load(&data_root, b"UNIVERSE\\SYSTEMS\\BR04\\br04.ini")
        .expect("br04's file");
    assert_eq!(file.dust, vec![b"Dust".to_vec()]);

    let system = create_id(b"ve04");
    let centre = Vector::new(48525.0, 0.0, 59572.0);
    let zone = dust_zone_at(&data, system, centre).expect("the smog cloud's dust");
    assert_eq!(
        (zone.name.as_slice(), zone.particles),
        (b"leedsdust".as_slice(), 75)
    );
    assert!(zone.immersion > 0.0, "immersion {}", zone.immersion);

    let camera = Transform {
        rotation: Matrix::IDENTITY,
        translation: Vector::new(centre.x, centre.y, centre.z + 60.0),
    };
    let mut dust = SpaceDust::<EffectId>::default();
    for name in &file.dust {
        dust.set_system_dust(name);
    }
    let mut effects = SpaceEffects::default();
    let mut fx = Hosts {
        particles: Particles,
        sounds: RecordingSounds::default(),
    };
    let update = |dust: &mut SpaceDust<EffectId>,
                  effects: &mut SpaceEffects,
                  fx: &mut Hosts<Particles, RecordingSounds>,
                  background: bool| {
        let mut host = DustFx {
            effects,
            db: &db,
            fx,
            particles: true,
        };
        dust.update(
            &camera,
            1.0,
            background,
            |p| dust_zone_at(&data, system, p),
            &mut host,
        );
    };

    update(&mut dust, &mut effects, &mut fx, true);
    assert_eq!(dust.zone_dust, b"leedsdust");
    let zone_level = dust.levels[1].expect("the zone dust placed");
    assert!(
        (zone_level - 75.0 * 0.002 * zone.immersion).abs() < 1e-6,
        "zone level {zone_level}"
    );
    assert!(dust.system.is_some() && dust.levels[2].is_none());
    let started = |effects: &SpaceEffects, id: Option<EffectId>| {
        id.and_then(|id| effects.particles.get(id))
            .is_some_and(|p| p.vis.is_some())
    };
    assert!(started(&effects, dust.zone), "the zone dust starts");
    assert!(started(&effects, dust.system), "the system dust starts");
    assert_eq!(effects.live(), 2);

    update(&mut dust, &mut effects, &mut fx, true);
    let system_level = dust.levels[2].expect("the system dust placed");
    assert!((system_level - 0.16).abs() < 1e-6, "{system_level}");

    // The background option off drops every effect, but without an early
    // return: the same update starts both again, so the system dust is
    // new and not yet placed.
    let system_before = dust.system;
    update(&mut dust, &mut effects, &mut fx, false);
    assert!(dust.levels[1].is_some() && dust.levels[2].is_none());
    assert!(started(&effects, dust.system) && started(&effects, dust.zone));
    assert!(system_before.is_some());
}
