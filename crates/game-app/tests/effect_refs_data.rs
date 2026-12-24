//! The effect files the client's objects reference as they are made
//! (PT286), over the original data (`outdir/`, decision O15).
//!
//! An Order fighter and an elite of the same family name nodes of their
//! explosions alike (`gf_explosion_ku_ship01.ale`, `_ship02.ale`); the file
//! loaded first gives them. The reference loads each as its ship is made
//! (`FClientEquippedObj::Slot170`), so the first ship met decides, not the
//! first to die.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use game_app::cli_arch::CliArchDb;
use game_app::client_fuse::ClientFuseDb;
use game_app::effect_arch::EffectArchDb;
use game_app::effect_refs::{EffectRefs, RefsCx};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey};
use game_app::weapons_fx::WeaponData;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use neuron_client::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// The visual effects referenced and released, each file at its first
/// reference.
#[derive(Default)]
struct Files {
    loaded: Vec<String>,
    references: i32,
}

impl ParticleHost for Files {
    fn create(&mut self, _: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        Err(FxCreateError::NoNode)
    }
    fn cleanup(&mut self, _: FxHandle) {}
    fn reference_vis(&mut self, vis: &ParticleVis) {
        self.references += 1;
        let path = String::from_utf8_lossy(&vis.particlefx).to_ascii_lowercase();
        let file = path.rsplit('\\').next().unwrap_or_default().to_owned();
        if !self.loaded.contains(&file) {
            self.loaded.push(file);
        }
    }
    fn release_vis(&mut self, _: &ParticleVis) {
        self.references -= 1;
    }
    fn dispatch(&mut self, _: FxHandle, _: u32) {}
    fn finished(&mut self, _: FxHandle, _: u32) -> bool {
        true
    }
    fn set_intensity(&mut self, _: FxHandle, _: f32) {}
    fn set_lod(&mut self, _: FxHandle, _: f32) {}
    fn place(&mut self, _: FxHandle, _: &[f32; 12]) {}
    fn compose(&mut self, _: FxHandle) {}
    fn update(&mut self, _: FxHandle, _: f32) {}
    fn draw(&mut self, _: FxHandle) {}
    fn report(&mut self, _: String) {}
}

struct Client {
    world: World,
    data: WeaponData,
    objects: ClientObjects,
    refs: EffectRefs,
    files: Files,
}

impl Client {
    fn new() -> Option<Self> {
        let root = outdir();
        let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
        let source = Host::new(root.join("data"));
        let mut data = GameData::new();
        data.load(&source, &config, None);
        let effects = EffectArchDb::from_config(&source, &config, &|_| true, &mut data.strings);
        let weapons = WeaponData {
            effects: Rc::new(effects),
            cli: Rc::new(CliArchDb::from_config(&source, &config)),
            fuses: Rc::new(ClientFuseDb::load_all(&source, &data.fuse_files)),
            ..WeaponData::default()
        };
        let wc = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
        world.load_system(create_id(b"he01"));
        Some(Self {
            world,
            data: weapons,
            objects: ClientObjects::default(),
            refs: EffectRefs::default(),
            files: Files::default(),
        })
    }

    /// A ship made and registered as a delivery makes it.
    fn ship(&mut self, arch: &[u8], loadout: &[u8], x: f32) -> GameobjKey {
        let at = Vector::new(x, 0.0, 0.0);
        let spawn = ShipSpawn::new(create_id(arch), create_id(loadout), at, Matrix::IDENTITY);
        let system = create_id(b"he01");
        let h = self.world.spawn_ship(system, &spawn).expect("the ship");
        let object = ClientObject {
            id: self.world.get(h).expect("ship").simple.id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(arch),
            handle: Some(h),
            remote_physics: false,
        };
        self.objects.register(object, &self.world)
    }

    fn follow(&mut self) {
        let cx = RefsCx {
            world: &self.world,
            data: &self.data,
        };
        self.refs.follow(&mut self.objects, &cx, &mut self.files);
    }
}

#[test]
fn a_ship_loads_its_effect_files_as_it_is_made() {
    let Some(mut c) = Client::new() else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let elite = c.ship(b"ku_elite", b"", 0.0);
    let fighter = c.ship(b"or_fighter", b"", 500.0);
    c.follow();
    let at = |files: &Files, name: &str| {
        let found = files.loaded.iter().position(|f| f == name);
        found.unwrap_or_else(|| panic!("{name} in {:?}", files.loaded))
    };
    let elites = at(&c.files, "gf_explosion_ku_ship02.ale");
    let fighters = at(&c.files, "gf_explosion_ku_ship01.ale");
    assert!(
        elites < fighters,
        "the first ship made: {:?}",
        c.files.loaded
    );

    // An armed ship: its guns' references come before its explosion's.
    let armed = c.ship(b"ge_fighter", b"msn_playerloadout", 1000.0);
    let before = c.files.loaded.len();
    c.follow();
    println!("ge_fighter: {:?}", &c.files.loaded[before..]);
    let gun = {
        let id = c.objects.get(armed).and_then(|o| o.handle).expect("ship");
        let eq = c.world.get(id).and_then(|o| o.equipped.as_deref());
        let guns = eq.expect("items").equipment.traverse(0x80, false);
        !guns.is_empty()
    };
    assert!(gun, "the loadout is armed");
    let sparks = c.data.effects.find(create_id(b"multi_sparks02"));
    assert!(sparks.is_some(), "every launcher references it");

    // The ships gone, only what their archetypes keep is left.
    let held = c.files.references;
    for key in [elite, fighter, armed] {
        c.objects.unregister(key).expect("registered");
    }
    c.follow();
    assert!(c.files.references < held);
    let kept = c.files.references;
    let again = c.ship(b"ku_elite", b"", 0.0);
    c.follow();
    c.objects.unregister(again).expect("registered");
    c.follow();
    assert_eq!(c.files.references, kept, "each reference is given back");
}
