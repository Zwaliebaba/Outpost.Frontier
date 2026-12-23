//! The player's shots against the C++ client (work package P5.6): run f1 of
//! `weapons_fire.txt` (`OUTPOST_CLIENT_ORACLE_DIR`), whose `fire` commands
//! write `effects.jsonl`: per shot the ship's `fire` record, a `gun` record
//! per gun and a `bolt` record per bolt `CliLauncherFireProjectiles` made.
//!
//! - `the_shots_equal_the_cpp_clients`: each shot rebuilt over `outdir/`
//!   (decision O15): the world in single player with he01 loaded, the
//!   player's ge_fighter with `newplayer.fl`'s equipment at the recorded
//!   pose and velocities, registered as the client's object; then
//!   [`weapons_fx::oracle_fire`] at the recorded distance. Its `fire`,
//!   `gun` and `bolt` lines equal the C++ client's, the frame aside (the
//!   rebuilt world has its own clock). A run without a bolt fails.
//!
//! Without the variable, or without the data, it prints a notice. Nothing
//! it reads or writes is committed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::effect_spawn::SpawnOptions;
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_effects::SpaceEffects;
use game_app::weapons_fx::{self, FireCx, WeaponData, WeaponsFx};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::data::equip_desc::EquipDesc;
use game_sim::data::loadout::read_equip_line;
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// One `effects.jsonl` line.
#[derive(Clone, Debug)]
struct Line(String);

impl Line {
    /// The line without its `{"frame":N,` head.
    fn body(&self) -> &str {
        self.0
            .find(",\"rec\"")
            .map_or(&self.0, |i| &self.0[i + 1..])
    }
    fn rec(&self) -> &str {
        self.raw("rec").trim_matches('"')
    }
    /// The raw text of a field's value.
    fn raw(&self, key: &str) -> &str {
        let pat = format!("\"{key}\":");
        let Some(at) = self.0.find(&pat) else {
            return "";
        };
        let rest = &self.0[at + pat.len()..];
        let end = if rest.starts_with('[') {
            rest.find(']').map_or(rest.len(), |i| i + 1)
        } else {
            rest.find([',', '}']).unwrap_or(rest.len())
        };
        &rest[..end]
    }
    fn uint(&self, key: &str) -> u32 {
        self.raw(key).parse().unwrap_or(0)
    }
    fn floats(&self, key: &str) -> Vec<f32> {
        self.raw(key)
            .trim_matches(['[', ']'])
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|s| f32::from_bits(u32::from_str_radix(s.trim_matches('"'), 16).unwrap_or(0)))
            .collect()
    }
    fn vector(&self, key: &str) -> Vector {
        let v = self.floats(key);
        Vector::new(v[0], v[1], v[2])
    }
}

/// One shot: the `fire` record and the lines after it.
struct Shot {
    fire: Line,
    lines: Vec<Line>,
}

fn shots(text: &str) -> Vec<Shot> {
    let mut out: Vec<Shot> = Vec::new();
    for l in text
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| Line(l.to_string()))
        // The particles' random generator, a frame's own record.
        .filter(|l| l.rec() != "pfxrand")
    {
        if l.rec() == "fire" {
            out.push(Shot {
                fire: l.clone(),
                lines: vec![l],
            });
        } else if let Some(s) = out.last_mut() {
            s.lines.push(l);
        }
    }
    out
}

/// `newplayer.fl`'s `[Player]` equipment, read as a loadout's lines
/// (`Loadout::ReadEquipLine`), ids from 34 in file order.
fn newplayer_equipment(data: &mut GameData) -> Vec<EquipDesc> {
    let Some(mut reader) = game_sim::data::open_ini(&Host::new(outdir()), b"newplayer.fl") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut id = 34u16;
    while reader.read_header() {
        if !reader.is_header(b"Player") {
            continue;
        }
        while reader.read_value() {
            if !reader.is_value(b"equip") {
                continue;
            }
            let mut desc = EquipDesc::new(&data.strings);
            read_equip_line(&mut reader, &mut desc, &mut data.strings);
            desc.id = id;
            id += 1;
            out.push(desc);
        }
    }
    out
}

#[test]
fn the_shots_equal_the_cpp_clients() {
    let Ok(dir) = std::env::var("OUTPOST_CLIENT_ORACLE_DIR") else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; no shot was compared");
        return;
    };
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; no shot was compared");
        return;
    };
    let text = std::fs::read_to_string(Path::new(&dir).join("effects.jsonl"))
        .expect("the run's effects.jsonl");
    let shots = shots(&text);
    let bolts = shots
        .iter()
        .flat_map(|s| &s.lines)
        .filter(|l| l.rec() == "bolt")
        .count();
    assert!(bolts > 0, "the run made no bolt: {} shots", shots.len());

    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let mut strings = data.strings.clone();
    let weapon_data = WeaponData {
        effects: std::rc::Rc::new(game_app::effect_arch::EffectArchDb::from_config(
            &data_root,
            &config,
            &|_| true,
            &mut strings,
        )),
        cli: std::rc::Rc::new(game_app::cli_arch::CliArchDb::from_config(
            &data_root, &config,
        )),
        debris: std::rc::Rc::default(),
        fuses: std::rc::Rc::default(),
        lights: std::rc::Rc::default(),
        light_anims: std::rc::Rc::default(),
        lods: std::rc::Rc::default(),
    };
    let equipment = newplayer_equipment(&mut data);
    let data = Arc::new(data);
    let he01 = create_id(b"he01");
    let mut compared = 0;
    for shot in &shots {
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world =
            World::new(Arc::clone(&data), config).with_assets(Assets::new(root.join("data")));
        world.load_system(he01);
        let f = &shot.fire;
        let o = f.floats("ori");
        let orientation =
            Matrix::from_rows([[o[0], o[1], o[2]], [o[3], o[4], o[5]], [o[6], o[7], o[8]]]);
        let mut spawn = ShipSpawn::new(create_id(b"ge_fighter"), 0, f.vector("pos"), orientation);
        spawn.velocity = f.vector("vel");
        spawn.angular_velocity = f.vector("angvel");
        spawn.owner_player = 1;
        spawn.id = Some(f.uint("ship"));
        spawn.equipment.clone_from(&equipment);
        let ship = world.spawn_ship(he01, &spawn).expect("the ship");
        // The guns as the C++ frame left them: their turret joints, and
        // their refire clocks long run out (a fresh world starts them at 0).
        for gun in shot.lines.iter().filter(|l| l.rec() == "gun") {
            let id = u16::try_from(gun.uint("id")).expect("an id");
            let (yaw, pitch) = (gun.floats("yaw")[0], gun.floats("pitch")[0]);
            world.set_gun_joints(ship, id, yaw, pitch);
            if let Some(equip) = world
                .get_mut(ship)
                .and_then(|o| o.equipped.as_deref_mut())
                .and_then(|eq| eq.equipment.by_id_mut(id))
                && let game_sim::equip::EquipKind::Gun(g) = &mut equip.kind
            {
                g.launcher.refire_elapsed = 10000.0;
            }
        }
        let mut objects = ClientObjects::default();
        objects.register(
            ClientObject {
                id: f.uint("ship"),
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"ge_fighter"),
                handle: Some(ship),
                remote_physics: false,
            },
            &world,
        );
        let mut effects = SpaceEffects {
            beam_texture: Some(0),
            ..SpaceEffects::default()
        };
        let mut fx = game_app::fx_host::no_fx();
        let mut weapons = WeaponsFx::default();
        let (pos, aim) = (f.vector("pos"), f.vector("aim"));
        let distance = {
            let (dx, dy, dz) = (
                f64::from(aim.x - pos.x),
                f64::from(aim.y - pos.y),
                f64::from(aim.z - pos.z),
            );
            (dx * dx + dy * dy + dz * dz).sqrt().round() as u32
        };
        let mut cx = FireCx {
            world: &mut world,
            objects: &mut objects,
            effects: &mut effects,
            db: &weapon_data.effects,
            cli: &weapon_data.cli,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            player: Some(ship),
            player_id: 1,
            first_person: false,
            single_player: true,
            player_state: None,
        };
        let (lines, _) = weapons_fx::oracle_fire(
            &mut weapons,
            &mut cx,
            ship,
            weapons_fx::FireAim::Ahead(distance),
            0,
        );
        let ours: Vec<Line> = lines.into_iter().map(Line).collect();
        let theirs = &shot.lines;
        let mut differ = Vec::new();
        for i in 0..ours.len().max(theirs.len()) {
            let a = theirs.get(i).map_or("(none)", Line::body);
            let b = ours.get(i).map_or("(none)", Line::body);
            if a != b {
                differ.push(format!("  C++:  {a}\n  port: {b}"));
            }
        }
        assert!(
            differ.is_empty(),
            "shot at frame {}: {} of {} lines differ\n{}",
            f.raw("frame"),
            differ.len(),
            theirs.len(),
            differ.join("\n")
        );
        compared += theirs.len();
    }
    println!(
        "{} shots, {bolts} bolts, {compared} lines equal",
        shots.len()
    );
}
