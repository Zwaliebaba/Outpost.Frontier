//! The light animations over the original data (`outdir/`, decision O15;
//! P5.6, `game_app::game_light`, D1406).
//!
//! - `every_effect_light_animation_is_defined`: `fx\lightanim.ini` loads,
//!   each section's last frame is its end, and every `lgt_effect` of the
//!   effect archetypes and every gun's `light_anim` names an animation it
//!   defines.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};

use game_app::cli_arch::CliArchDb;
use game_app::effect_arch::EffectArchDb;
use game_app::game_light::{LIGHT_ANIM_PATH, LightAnimDb};
use game_sim::data::DataSource;
use game_sim::data::config::{DataConfig, GameData};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn every_effect_light_animation_is_defined() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let bytes = source.read(LIGHT_ANIM_PATH).expect("fx\\lightanim.ini");
    let db = LightAnimDb::load(LIGHT_ANIM_PATH, bytes);
    assert!(db.anims.len() > 20, "{} animations", db.anims.len());
    for anim in &db.anims {
        let last = anim.frames.last().expect("frames");
        assert_eq!(
            last.end_marker,
            -1,
            "{:?}",
            String::from_utf8_lossy(&anim.name)
        );
        assert!(anim.frames.iter().all(|f| f.intensity > 0.0));
    }
    let flash = &db.anims[db.find(b"gun_flash").expect("gun_flash")];
    assert_eq!(flash.frames.len(), 2);
    assert_eq!(flash.frames[1].rgb, [255, 200, 128]);

    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let mut lit = 0;
    for arch in effects.effects.values() {
        if arch.lgt_radius > 0.0 {
            lit += 1;
        }
        if !arch.lgt_effect.is_empty() {
            assert!(
                db.find(&arch.lgt_effect).is_some(),
                "{}",
                String::from_utf8_lossy(&arch.lgt_effect)
            );
        }
    }
    assert!(lit > 0, "no effect has a light");
    let cli = CliArchDb::from_config(&source, &config);
    let mut guns = 0;
    for launcher in cli.launchers.values() {
        if launcher.light_anim.is_empty() {
            continue;
        }
        guns += 1;
        assert!(
            db.find(&launcher.light_anim).is_some(),
            "{}",
            String::from_utf8_lossy(&launcher.light_anim)
        );
    }
    assert!(guns > 0, "no gun has a light animation");
}

/// PT75's rocks (neb1 f220, run 50131435075): the Badlands' dynamic
/// asteroid names `gf_blsmallasteroid` as its `particle_effect`, an effect
/// the effect database holds; the mineable one names none.
#[test]
fn the_badlands_dynamic_asteroid_has_its_particle_effect() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let cli = CliArchDb::from_config(&source, &config);
    let effect = neuron_core::id::create_id(b"gf_blsmallasteroid");
    assert_eq!(
        cli.dynamic_asteroid_effect(neuron_core::id::create_id(b"DAsteroid_badlands_small1")),
        Some(effect)
    );
    assert_eq!(
        cli.dynamic_asteroid_effect(neuron_core::id::create_id(b"DAsteroid_mineable_small1")),
        None
    );
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    assert!(db.find(effect).is_some(), "gf_blsmallasteroid is an effect");
}
