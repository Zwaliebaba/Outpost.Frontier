//! The client archetype companions of the launchers and projectiles
//! (`Archetype::ICliObj`, `client_cliobj.cpp`; work package P5.6): the keys
//! an equipment file gives the client and the shared loaders hand to the
//! companion (`ReadUnknown`), which game-sim leaves out (divergence D117).
//!
//! - `[Gun]` makes an `FCliGun`, `[MineDropper]` and
//!   `[CounterMeasureDropper]` an `FCliLauncher` ([`LauncherCompanion`]):
//!   `flash_radius` (4 by default), `light_anim` (at most 31 bytes),
//!   `flash_particle_name`, `dry_fire_sound`, and the gun's
//!   `turret_sound`.
//! - `[Munition]` makes an `FCliMunition`, `[Mine]` and `[CounterMeasure]`
//!   an `FCliProj` ([`ProjCompanion`]): `const_effect_delay` (0 by
//!   default), `const_effect`, `one_shot_sound`, and the munition's
//!   `munition_hit_effect` list.
//!
//! The names are kept as their ids (`CreateID`), 0 for none. A section
//! whose nickname an earlier one took is dropped with its companion, as
//! `LoadEquipment` drops the record (`bReload` is always false).

use std::collections::BTreeMap;

use game_sim::data::DataSource;
use game_sim::data::archetype::equipment::SECTIONS as EQUIPMENT_SECTIONS;
use game_sim::data::config::DataConfig;
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;

/// The equipment sections whose companion this module keeps, and which.
const SECTIONS: [(&[u8], Kind); 11] = [
    (b"Gun", Kind::Gun),
    (b"MineDropper", Kind::Launcher),
    (b"CounterMeasureDropper", Kind::Launcher),
    (b"Munition", Kind::Munition),
    (b"Mine", Kind::Projectile),
    (b"CounterMeasure", Kind::Projectile),
    (b"AttachedFX", Kind::AttachedFx),
    (b"Thruster", Kind::Thruster),
    (b"InternalFX", Kind::InternalFx),
    (b"Tractor", Kind::Tractor),
    (b"Engine", Kind::Engine),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Gun,
    Launcher,
    Munition,
    Projectile,
    AttachedFx,
    Thruster,
    InternalFx,
    Tractor,
    Engine,
}

/// `FCliEngine` (`CliEQEngine`, 0xac bytes): the engine's sounds and
/// effects.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineCompanion {
    /// +0x54 `inside_sound_cone` (`get_value_int`).
    pub inside_sound_cone: i32,
    /// +0x58 `outside_sound_cone` (360 by default).
    pub outside_sound_cone: i32,
    /// +0x5c `outside_cone_attenuation`.
    pub outside_cone_attenuation: f32,
    /// +0x60 `rumble_sound`.
    pub rumble_sound: u32,
    /// +0x64 `rumble_pitch_range` (the second forced up to the first).
    pub rumble_pitch_range: [i32; 2],
    /// +0x6c `rumble_atten_range`.
    pub rumble_atten_range: [i32; 2],
    /// +0x74 `character_start_sound`.
    pub character_start_sound: u32,
    /// +0x78 `character_loop_sound`.
    pub character_loop_sound: u32,
    /// +0x7c `character_pitch_range`.
    pub character_pitch_range: [i32; 2],
    /// +0x84 `engine_kill_sound`.
    pub engine_kill_sound: u32,
    /// +0x88 `cruise_start_sound`.
    pub cruise_start_sound: u32,
    /// +0x8c `cruise_loop_sound`.
    pub cruise_loop_sound: u32,
    /// +0x90 `cruise_stop_sound`.
    pub cruise_stop_sound: u32,
    /// +0x94 `cruise_disrupt_sound`.
    pub cruise_disrupt_sound: u32,
    /// +0x98 `cruise_backfire_sound`.
    pub cruise_backfire_sound: u32,
    /// +0x9c `flame_effect`.
    pub flame_effect: u32,
    /// +0xa0 `trail_effect`.
    pub trail_effect: u32,
    /// +0xa4 `trail_effect_player`.
    pub trail_effect_player: u32,
    /// +0xa8 `cruise_disrupt_effect`.
    pub cruise_disrupt_effect: u32,
}

impl EngineCompanion {
    /// `FCliEngine::FCliEngine`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            outside_sound_cone: 0x168,
            ..Self::default()
        }
    }

    /// `FCliEngine::ReadUnknown`: true when the key was this companion's.
    /// A range whose first value is greater takes the first for both
    /// (`ReadEngineRange`; its `log_link` report is compiled out).
    pub fn read(&mut self, reader: &mut IniReader) -> bool {
        let id = |reader: &mut IniReader| create_id(&reader.value_string());
        let range = |reader: &mut IniReader| {
            let (a, b) = (reader.value_int(0), reader.value_int(1));
            [a, if a > b { a } else { b }]
        };
        let ids: [(&[u8], &mut u32); 13] = [
            (b"flame_effect", &mut self.flame_effect),
            (b"trail_effect", &mut self.trail_effect),
            (b"trail_effect_player", &mut self.trail_effect_player),
            (b"cruise_disrupt_effect", &mut self.cruise_disrupt_effect),
            (b"rumble_sound", &mut self.rumble_sound),
            (b"character_start_sound", &mut self.character_start_sound),
            (b"character_loop_sound", &mut self.character_loop_sound),
            (b"cruise_start_sound", &mut self.cruise_start_sound),
            (b"cruise_loop_sound", &mut self.cruise_loop_sound),
            (b"cruise_stop_sound", &mut self.cruise_stop_sound),
            (b"cruise_disrupt_sound", &mut self.cruise_disrupt_sound),
            (b"cruise_backfire_sound", &mut self.cruise_backfire_sound),
            (b"engine_kill_sound", &mut self.engine_kill_sound),
        ];
        for (key, slot) in ids {
            if reader.is_value(key) {
                *slot = id(reader);
                return true;
            }
        }
        if reader.is_value(b"inside_sound_cone") {
            self.inside_sound_cone = reader.value_int(0);
        } else if reader.is_value(b"outside_sound_cone") {
            self.outside_sound_cone = reader.value_int(0);
        } else if reader.is_value(b"outside_cone_attenuation") {
            self.outside_cone_attenuation = reader.value_float(0) as f32;
        } else if reader.is_value(b"rumble_pitch_range") {
            self.rumble_pitch_range = range(reader);
        } else if reader.is_value(b"rumble_atten_range") {
            self.rumble_atten_range = range(reader);
        } else if reader.is_value(b"character_pitch_range") {
            self.character_pitch_range = range(reader);
        } else {
            return false;
        }
        true
    }
}

/// The client companion of an equipment item the equip-FX wrappers read
/// (`client_cliobj.cpp`'s `CliEQ*` classes).
#[derive(Clone, Debug, PartialEq)]
pub enum EqCompanion {
    /// `FCliEQAttachedFX` (0x5c bytes).
    AttachedFx {
        /// +0x54 `particles`'s id.
        particles: u32,
        /// +0x58 `use_throttle`.
        use_throttle: bool,
    },
    /// `FCliEQThruster` (0x5c bytes).
    Thruster {
        /// +0x54 `particles`'s id.
        particles: u32,
        /// +0x58 `hp_particles`.
        hp_particles: Vec<u8>,
    },
    /// `FCliInternalFx` (`CliEQInternalFX`, 0x64 bytes).
    InternalFx {
        /// +0x54 `use_sound`'s id.
        use_sound: u32,
        /// +0x58 `inside_sound_cone` (360 by default).
        inside_sound_cone: f32,
        /// +0x5c `outside_sound_cone` (360 by default).
        outside_sound_cone: f32,
        /// +0x60 `outside_cone_attenuation`.
        outside_cone_attenuation: f32,
    },
    /// `FCliEngine` (`CliEQEngine`).
    Engine(Box<EngineCompanion>),
    /// `FCliTractor` (`CliEQTractor`, 0x60 bytes).
    Tractor {
        /// +0x54 `color`, each value through `ftol` to its low byte (0xff
        /// each by default).
        color: [u8; 3],
        /// +0x58 `operating_effect`'s id.
        operating_effect: u32,
        /// +0x5c `tractor_complete_snd`'s id.
        complete_sound: u32,
    },
}

impl EqCompanion {
    /// The constructor's companion of a kind; none for a kind without one.
    fn new(kind: Kind) -> Option<Self> {
        Some(match kind {
            Kind::AttachedFx => Self::AttachedFx {
                particles: 0,
                use_throttle: false,
            },
            Kind::Thruster => Self::Thruster {
                particles: 0,
                hp_particles: Vec::new(),
            },
            Kind::InternalFx => Self::InternalFx {
                use_sound: 0,
                inside_sound_cone: 360.0,
                outside_sound_cone: 360.0,
                outside_cone_attenuation: 0.0,
            },
            Kind::Tractor => Self::Tractor {
                color: [0xff; 3],
                operating_effect: 0,
                complete_sound: 0,
            },
            Kind::Engine => Self::Engine(Box::new(EngineCompanion::new())),
            _ => return None,
        })
    }

    /// The class's `ReadUnknown`: true when the key was this companion's.
    pub fn read(&mut self, reader: &mut IniReader) -> bool {
        let id = |reader: &mut IniReader| create_id(&reader.value_string());
        match self {
            Self::Engine(engine) => return engine.read(reader),
            Self::AttachedFx {
                particles,
                use_throttle,
            } => {
                if reader.is_value(b"particles") {
                    *particles = id(reader);
                } else if reader.is_value(b"use_throttle") {
                    *use_throttle = reader.value_bool(0);
                } else {
                    return false;
                }
            }
            Self::Thruster {
                particles,
                hp_particles,
            } => {
                if reader.is_value(b"particles") {
                    *particles = id(reader);
                } else if reader.is_value(b"hp_particles") {
                    *hp_particles = reader.value_string();
                } else {
                    return false;
                }
            }
            Self::InternalFx {
                use_sound,
                inside_sound_cone,
                outside_sound_cone,
                outside_cone_attenuation,
            } => {
                if reader.is_value(b"use_sound") {
                    *use_sound = id(reader);
                } else if reader.is_value(b"inside_sound_cone") {
                    *inside_sound_cone = reader.value_float(0) as f32;
                } else if reader.is_value(b"outside_sound_cone") {
                    *outside_sound_cone = reader.value_float(0) as f32;
                } else if reader.is_value(b"outside_cone_attenuation") {
                    *outside_cone_attenuation = reader.value_float(0) as f32;
                } else {
                    return false;
                }
            }
            Self::Tractor {
                color,
                operating_effect,
                complete_sound,
            } => {
                if reader.is_value(b"color") {
                    for (i, c) in (0u32..).zip(color.iter_mut()) {
                        let v = reader.value_float(i) as f32;
                        *c = neuron_core::num::trunc_to_i32(f64::from(v)).to_le_bytes()[0];
                    }
                } else if reader.is_value(b"operating_effect") {
                    *operating_effect = id(reader);
                } else if reader.is_value(b"tractor_complete_snd") {
                    *complete_sound = id(reader);
                } else {
                    return false;
                }
            }
        }
        true
    }
}

/// `FCliLauncher` (`CliEQLauncher`) and `FCliGun` (`CliEQGun`).
#[derive(Clone, Debug, PartialEq)]
pub struct LauncherCompanion {
    /// +0x54 `flash_particle_name`'s id.
    pub flash_particle: u32,
    /// +0x58 `flash_radius`.
    pub flash_radius: f32,
    /// +0x5c `light_anim`, at most 31 bytes.
    pub light_anim: Vec<u8>,
    /// +0x80 `dry_fire_sound`'s id.
    pub dry_fire_sound: u32,
    /// +0x84 the gun's `turret_sound` id; `None` for a mine or
    /// counter-measure dropper.
    pub turret_sound: Option<u32>,
}

impl LauncherCompanion {
    /// `FCliLauncher::FCliLauncher` (and `FCliGun`'s for a gun).
    #[must_use]
    pub fn new(gun: bool) -> Self {
        Self {
            flash_particle: 0,
            flash_radius: 4.0,
            light_anim: Vec::new(),
            dry_fire_sound: 0,
            turret_sound: gun.then_some(0),
        }
    }

    /// `FCliLauncher::ReadUnknown` (`FCliGun`'s adds `turret_sound`): true
    /// when the key was this companion's.
    pub fn read(&mut self, reader: &mut IniReader) -> bool {
        if reader.is_value(b"flash_radius") {
            self.flash_radius = reader.value_float(0) as f32;
        } else if reader.is_value(b"light_anim") {
            // `AssignLightAnim`: the first 31 bytes.
            let mut text = reader.value_string();
            text.truncate(0x1f);
            self.light_anim = text;
        } else if reader.is_value(b"flash_particle_name") {
            self.flash_particle = create_id(&reader.value_string());
        } else if reader.is_value(b"dry_fire_sound") {
            self.dry_fire_sound = create_id(&reader.value_string());
        } else if self.turret_sound.is_some() && reader.is_value(b"turret_sound") {
            self.turret_sound = Some(create_id(&reader.value_string()));
        } else {
            return false;
        }
        true
    }
}

/// `FCliProj` (`CliProj`) and `FCliMunition` (`CliMunition`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjCompanion {
    /// +0x54 `const_effect_delay`.
    pub const_effect_delay: f32,
    /// +0x58 `const_effect`'s id.
    pub const_effect: u32,
    /// +0x5c `one_shot_sound`'s id.
    pub one_shot_sound: u32,
    /// +0x64 the munition's `munition_hit_effect` ids, in file order;
    /// `None` for a mine or counter-measure.
    pub hit_effects: Option<Vec<u32>>,
}

impl ProjCompanion {
    /// `FCliProj::FCliProj` (and `FCliMunition`'s for a munition).
    #[must_use]
    pub fn new(munition: bool) -> Self {
        Self {
            hit_effects: munition.then(Vec::new),
            ..Self::default()
        }
    }

    /// `FCliProj::ReadUnknown` (`FCliMunition`'s repeats its keys and adds
    /// `munition_hit_effect`): true when the key was this companion's.
    pub fn read(&mut self, reader: &mut IniReader) -> bool {
        if reader.is_value(b"const_effect_delay") {
            self.const_effect_delay = reader.value_float(0) as f32;
        } else if reader.is_value(b"const_effect") {
            self.const_effect = create_id(&reader.value_string());
        } else if reader.is_value(b"one_shot_sound") {
            self.one_shot_sound = create_id(&reader.value_string());
        } else if let Some(hits) = self.hit_effects.as_mut()
            && reader.is_value(b"munition_hit_effect")
        {
            hits.push(create_id(&reader.value_string()));
        } else {
            return false;
        }
        true
    }
}

/// The companions of the launchers and projectiles, by the archetype's
/// nickname id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CliArchDb {
    /// The guns', mine droppers' and counter-measure droppers'.
    pub launchers: BTreeMap<u32, LauncherCompanion>,
    /// The munitions', mines' and counter-measures'.
    pub projectiles: BTreeMap<u32, ProjCompanion>,
    /// The attached-FX, thruster, internal-FX and tractor items'.
    pub equipment: BTreeMap<u32, EqCompanion>,
    /// Every equipment nickname a record took, for the first-definition
    /// rule.
    taken: std::collections::BTreeSet<u32>,
}

impl CliArchDb {
    /// Every `[Data] equipment` file of `config`, in file order.
    #[must_use]
    pub fn from_config(source: &dyn DataSource, config: &DataConfig) -> Self {
        let mut db = Self::default();
        for entry in &config.entries {
            if entry.key.eq_ignore_ascii_case(b"equipment") {
                db.load_ini(source, &entry.value);
            }
        }
        db
    }

    /// One equipment file; false when it does not open.
    pub fn load_ini(&mut self, source: &dyn DataSource, path: &[u8]) -> bool {
        let Some(mut reader) = game_sim::data::open_ini(source, path) else {
            return false;
        };
        self.read(&mut reader);
        true
    }

    /// The sections of an open reader.
    pub fn read(&mut self, reader: &mut IniReader) {
        while reader.read_header() {
            if !EQUIPMENT_SECTIONS.iter().any(|(n, _)| reader.is_header(n)) {
                continue;
            }
            let kind = SECTIONS
                .iter()
                .find(|(n, _)| reader.is_header(n))
                .map(|&(_, k)| k);
            let mut nickname = 0;
            let mut launcher = match kind {
                Some(Kind::Gun) => Some(LauncherCompanion::new(true)),
                Some(Kind::Launcher) => Some(LauncherCompanion::new(false)),
                _ => None,
            };
            let mut projectile = match kind {
                Some(Kind::Munition) => Some(ProjCompanion::new(true)),
                Some(Kind::Projectile) => Some(ProjCompanion::new(false)),
                _ => None,
            };
            let mut equipment = kind.and_then(EqCompanion::new);
            while reader.read_value() {
                if reader.is_value(b"nickname") {
                    nickname = create_id(&reader.value_string());
                } else if let Some(l) = launcher.as_mut() {
                    l.read(reader);
                } else if let Some(p) = projectile.as_mut() {
                    p.read(reader);
                } else if let Some(q) = equipment.as_mut() {
                    q.read(reader);
                }
            }
            if nickname == 0 || !self.taken.insert(nickname) {
                continue;
            }
            if let Some(l) = launcher {
                self.launchers.insert(nickname, l);
            }
            if let Some(p) = projectile {
                self.projectiles.insert(nickname, p);
            }
            if let Some(q) = equipment {
                self.equipment.insert(nickname, q);
            }
        }
    }

    /// A launcher's companion.
    #[must_use]
    pub fn launcher(&self, nickname: u32) -> Option<&LauncherCompanion> {
        self.launchers.get(&nickname)
    }

    /// An attached-FX, thruster, internal-FX or tractor item's companion.
    #[must_use]
    pub fn equipment(&self, nickname: u32) -> Option<&EqCompanion> {
        self.equipment.get(&nickname)
    }

    /// A projectile's companion.
    #[must_use]
    pub fn projectile(&self, nickname: u32) -> Option<&ProjCompanion> {
        self.projectiles.get(&nickname)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(text: &str) -> CliArchDb {
        let mut reader = IniReader::new();
        assert!(reader.open_memory(text.as_bytes()));
        let mut db = CliArchDb::default();
        db.read(&mut reader);
        db
    }

    #[test]
    fn a_gun_and_its_munition_keep_their_client_keys() {
        let db = db(
            "[Gun]\nnickname = g\nflash_particle_name = flash\nflash_radius = 15\n\
             light_anim = l_gun01_flash\nturret_sound = turn\nhit_pts = 400\n\
             [Munition]\nnickname = m\nconst_effect = proj\nmunition_hit_effect = hit1\n\
             munition_hit_effect = hit2\none_shot_sound = fire\nlifetime = 0.8\n",
        );
        let g = db.launcher(create_id(b"g")).expect("gun");
        assert_eq!(g.flash_particle, create_id(b"flash"));
        assert_eq!(g.flash_radius, 15.0);
        assert_eq!(g.light_anim, b"l_gun01_flash");
        assert_eq!(g.turret_sound, Some(create_id(b"turn")));
        let m = db.projectile(create_id(b"m")).expect("munition");
        assert_eq!(m.const_effect, create_id(b"proj"));
        assert_eq!(m.const_effect_delay, 0.0);
        assert_eq!(m.one_shot_sound, create_id(b"fire"));
        assert_eq!(
            m.hit_effects,
            Some(vec![create_id(b"hit1"), create_id(b"hit2")])
        );
    }

    #[test]
    fn the_defaults_the_light_cut_and_the_first_definition() {
        let db = db("[MineDropper]\nnickname = d\nturret_sound = t\n\
             light_anim = 0123456789012345678901234567890123\n\
             [Mine]\nnickname = mine\nmunition_hit_effect = x\nconst_effect_delay = 0.5\n\
             [Power]\nnickname = p\n[Gun]\nnickname = p\nflash_radius = 9\n\
             [Mine]\nnickname = mine\nconst_effect = late\n");
        let d = db.launcher(create_id(b"d")).expect("dropper");
        assert_eq!(d.flash_radius, 4.0);
        assert_eq!(d.turret_sound, None);
        assert_eq!(d.light_anim.len(), 31);
        let mine = db.projectile(create_id(b"mine")).expect("mine");
        assert_eq!(mine.hit_effects, None);
        assert_eq!(mine.const_effect_delay, 0.5);
        assert_eq!(mine.const_effect, 0);
        assert!(db.launcher(create_id(b"p")).is_none());
    }

    #[test]
    fn the_equipment_companions_read() {
        let db = db(
            "[AttachedFX]\nnickname = afx\nparticles = p\nuse_throttle = true\n\
                     [Thruster]\nnickname = thr\nparticles = q\nhp_particles = HpEngine\n\
                     [InternalFX]\nnickname = ifx\nuse_sound = s\ninside_sound_cone = 20\n\
                     [Tractor]\nnickname = tr\ncolor = 300, 2.9, -1\noperating_effect = e\n\
                     [InternalFX]\nnickname = bare\n",
        );
        assert_eq!(
            db.equipment(create_id(b"afx")),
            Some(&EqCompanion::AttachedFx {
                particles: create_id(b"p"),
                use_throttle: true
            })
        );
        assert_eq!(
            db.equipment(create_id(b"thr")),
            Some(&EqCompanion::Thruster {
                particles: create_id(b"q"),
                hp_particles: b"HpEngine".to_vec()
            })
        );
        assert_eq!(
            db.equipment(create_id(b"ifx")),
            Some(&EqCompanion::InternalFx {
                use_sound: create_id(b"s"),
                inside_sound_cone: 20.0,
                outside_sound_cone: 360.0,
                outside_cone_attenuation: 0.0
            })
        );
        // `ftol` then the low byte: 300 wraps to 44, 2.9 truncates, -1 is 0xff.
        assert_eq!(
            db.equipment(create_id(b"tr")),
            Some(&EqCompanion::Tractor {
                color: [44, 2, 0xff],
                operating_effect: create_id(b"e"),
                complete_sound: 0
            })
        );
        assert!(matches!(
            db.equipment(create_id(b"bare")),
            Some(EqCompanion::InternalFx { use_sound: 0, .. })
        ));
    }

    #[test]
    fn the_engine_companion_reads() {
        let db = db(
            "[Engine]\nnickname = eng\nflame_effect = flame\ntrail_effect = trail\n\
                     rumble_sound = rumble\nrumble_pitch_range = 5, -3\n\
                     character_pitch_range = -2, 4\ninside_sound_cone = 20\n\
                     cruise_loop_sound = cruise\n",
        );
        let Some(EqCompanion::Engine(e)) = db.equipment(create_id(b"eng")) else {
            panic!("an engine companion");
        };
        assert_eq!(e.flame_effect, create_id(b"flame"));
        assert_eq!(e.trail_effect, create_id(b"trail"));
        assert_eq!(e.rumble_sound, create_id(b"rumble"));
        assert_eq!(
            e.rumble_pitch_range,
            [5, 5],
            "out of order: the first for both"
        );
        assert_eq!(e.character_pitch_range, [-2, 4]);
        assert_eq!(e.inside_sound_cone, 20);
        assert_eq!(e.outside_sound_cone, 360, "the constructor's");
        assert_eq!(e.cruise_loop_sound, create_id(b"cruise"));
        assert_eq!(e.trail_effect_player, 0);
    }
}
