//! The debris archetypes of the original data (`outdir/`, decision O15;
//! work package P5.6): `OutpostFrontier.ini`'s `[Data] debris` files.
//!
//! - `the_shipped_debris_reads`: every `[Debris]` section of
//!   `fx\explosions.ini` loads without a report, and `debris_small_ship`
//!   carries its values. Without the data it prints a notice.

use std::path::{Path, PathBuf};

use game_app::debris_arch::{DeathMethod, DebrisArchDb};
use game_sim::data::config::DataConfig;
use neuron_core::id::create_id;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn the_shipped_debris_reads() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was read");
        return;
    };
    let text = std::fs::read_to_string(root.join("data/FX/explosions.ini")).expect("the file");
    let sections = text
        .lines()
        .filter(|l| l.trim().eq_ignore_ascii_case("[Debris]"))
        .count();
    let db = DebrisArchDb::from_config(&Host::new(root.join("data")), &config);
    assert_eq!(db.records.len(), sections, "{:?}", db.reports);
    assert!(db.reports.is_empty(), "{:?}", db.reports);
    let d = db
        .find(create_id(b"debris_small_ship"))
        .expect("debris_small_ship");
    assert_eq!(d.death_method, DeathMethod::Exploding);
    assert_eq!((d.lifetime_min, d.lifetime_max), (0.100_000_001, 5.0));
    assert_eq!(d.linear_drag, 0.009_999_999_78);
    assert_eq!(d.trail, create_id(b"gf_explosion_debris_trail01"));
    assert_eq!(d.explosion, create_id(b"explosion_small_debris"));
    println!("{} debris records", db.records.len());
}
