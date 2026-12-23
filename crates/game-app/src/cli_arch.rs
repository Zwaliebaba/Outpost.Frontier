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
const SECTIONS: [(&[u8], Kind); 13] = [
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
    (b"TradeLane", Kind::TradeLane),
    (b"Engine", Kind::Engine),
    (b"ShieldGenerator", Kind::ShieldGenerator),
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
    TradeLane,
    Engine,
    ShieldGenerator,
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
    /// `FCliTradeLane` (`CliEQTradeLane`, 0xc8 bytes), which the client's
    /// trade lanes read ([`crate::tradelane`]).
    TradeLane(TradeLaneCompanion),
    /// `FCliShieldGenerator` (`CliEQShieldGenerator`, 0x70 bytes).
    ShieldGenerator {
        /// +0x54 `shield_collapse_particle`.
        collapse_particle: u32,
        /// +0x58 `shield_collapse_sound`.
        collapse_sound: u32,
        /// +0x5c `shield_rebuilt_sound`.
        rebuilt_sound: u32,
        /// +0x60 `shield_hit_effects`: each line's distance threshold and
        /// its effects' ids, in file order (`PickShieldHitEffect` picks
        /// one by the hit's damage).
        hit_effects: Vec<(f32, Vec<u32>)>,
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
            Kind::TradeLane => Self::TradeLane(TradeLaneCompanion::default()),
            Kind::Engine => Self::Engine(Box::new(EngineCompanion::new())),
            Kind::ShieldGenerator => Self::ShieldGenerator {
                collapse_particle: 0,
                collapse_sound: 0,
                rebuilt_sound: 0,
                hit_effects: Vec::new(),
            },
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
            Self::TradeLane(lane) => return lane.read(reader),
            Self::ShieldGenerator {
                collapse_particle,
                collapse_sound,
                rebuilt_sound,
                hit_effects,
            } => {
                if reader.is_value(b"shield_collapse_particle") {
                    *collapse_particle = id(reader);
                } else if reader.is_value(b"shield_collapse_sound") {
                    *collapse_sound = id(reader);
                } else if reader.is_value(b"shield_rebuilt_sound") {
                    *rebuilt_sound = id(reader);
                } else if reader.is_value(b"shield_hit_effects") {
                    // The threshold (value 0), then every value up to the
                    // first empty one an effect id.
                    let threshold = reader.value_float(0) as f32;
                    let mut ids = Vec::new();
                    let mut index = 1;
                    while !reader.is_value_empty(index) {
                        ids.push(create_id(&reader.value_string_at(index)));
                        index += 1;
                    }
                    hit_effects.push((threshold, ids));
                } else {
                    return false;
                }
            }
        }
        true
    }
}

/// `FCliTradeLane` (`CliEQTradeLane`, `client_cliobj.cpp:700-747`): the
/// trade-lane effects' ids (0 for none) and their timings. The effect
/// references (+0xb0, +0xb4) and the base `FCliObj` keys are not kept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TradeLaneCompanion {
    /// +0x54 `tl_player_enter`.
    pub player_enter: u32,
    /// +0x58 `tl_player_travel`.
    pub player_travel: u32,
    /// +0x5c `tl_player_splash`.
    pub player_splash: u32,
    /// +0x60 `tl_player_exit`.
    pub player_exit: u32,
    /// +0x64 `tl_player_disrupt`.
    pub player_disrupt: u32,
    /// +0x68 `tl_ship_enter`.
    pub ship_enter: u32,
    /// +0x6c `tl_ship_travel`.
    pub ship_travel: u32,
    /// +0x70 `tl_ship_splash`.
    pub ship_splash: u32,
    /// +0x74 `tl_ship_exit`.
    pub ship_exit: u32,
    /// +0x78 `tl_ship_disrupt`.
    pub ship_disrupt: u32,
    /// +0x7c `tl_ring_active`.
    pub ring_active: u32,
    /// +0x80 `tl_ring_shield`.
    pub ring_shield: u32,
    /// +0x84 `tl_ring_tube`.
    pub ring_tube: u32,
    /// +0x88 `tl_ring_active_start`.
    pub ring_active_start: u32,
    /// +0x8c `tl_ring_active_loop`.
    pub ring_active_loop: u32,
    /// +0x90 `tl_ring_active_end`.
    pub ring_active_end: u32,
    /// +0x94 `secs_before_enter` (1).
    pub secs_before_enter: f32,
    /// +0x98 `secs_before_exit` (1).
    pub secs_before_exit: f32,
    /// +0x9c `secs_before_splash` (1).
    pub secs_before_splash: f32,
    /// +0xa0 `activation_start` (600).
    pub activation_start: f32,
    /// +0xa4 `activation_end` (300).
    pub activation_end: f32,
    /// +0xa8 `spin_accel` (25).
    pub spin_accel: f32,
    /// +0xac `spin_max` (50).
    pub spin_max: f32,
}

impl Default for TradeLaneCompanion {
    /// `FCliTradeLane::FCliTradeLane`.
    fn default() -> Self {
        Self {
            player_enter: 0,
            player_travel: 0,
            player_splash: 0,
            player_exit: 0,
            player_disrupt: 0,
            ship_enter: 0,
            ship_travel: 0,
            ship_splash: 0,
            ship_exit: 0,
            ship_disrupt: 0,
            ring_active: 0,
            ring_shield: 0,
            ring_tube: 0,
            ring_active_start: 0,
            ring_active_loop: 0,
            ring_active_end: 0,
            secs_before_enter: 1.0,
            secs_before_exit: 1.0,
            secs_before_splash: 1.0,
            activation_start: 600.0,
            activation_end: 300.0,
            spin_accel: 25.0,
            spin_max: 50.0,
        }
    }
}

impl TradeLaneCompanion {
    /// `FCliTradeLane::ReadUnknown`: the sixteen id keys
    /// (`CreateID(get_value_string())`), then the seven floats
    /// (`get_value_float(0)`); true when the key was one of them.
    pub fn read(&mut self, reader: &mut IniReader) -> bool {
        let ids: [(&[u8], &mut u32); 16] = [
            (b"tl_player_enter", &mut self.player_enter),
            (b"tl_player_travel", &mut self.player_travel),
            (b"tl_player_splash", &mut self.player_splash),
            (b"tl_player_exit", &mut self.player_exit),
            (b"tl_player_disrupt", &mut self.player_disrupt),
            (b"tl_ship_enter", &mut self.ship_enter),
            (b"tl_ship_travel", &mut self.ship_travel),
            (b"tl_ship_splash", &mut self.ship_splash),
            (b"tl_ship_exit", &mut self.ship_exit),
            (b"tl_ship_disrupt", &mut self.ship_disrupt),
            (b"tl_ring_active", &mut self.ring_active),
            (b"tl_ring_shield", &mut self.ring_shield),
            (b"tl_ring_tube", &mut self.ring_tube),
            (b"tl_ring_active_start", &mut self.ring_active_start),
            (b"tl_ring_active_loop", &mut self.ring_active_loop),
            (b"tl_ring_active_end", &mut self.ring_active_end),
        ];
        for (key, field) in ids {
            if reader.is_value(key) {
                *field = create_id(&reader.value_string());
                return true;
            }
        }
        let floats: [(&[u8], &mut f32); 7] = [
            (b"secs_before_enter", &mut self.secs_before_enter),
            (b"secs_before_exit", &mut self.secs_before_exit),
            (b"secs_before_splash", &mut self.secs_before_splash),
            (b"activation_start", &mut self.activation_start),
            (b"activation_end", &mut self.activation_end),
            (b"spin_max", &mut self.spin_max),
            (b"spin_accel", &mut self.spin_accel),
        ];
        for (key, field) in floats {
            if reader.is_value(key) {
                *field = reader.value_float(0) as f32;
                return true;
            }
        }
        false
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
    /// +0x60 the munition's `HP_trail_parent`: the hardpoint a guided
    /// munition's `const_effect` sits on; empty for none, a mine or a
    /// counter-measure.
    pub trail_parent: Vec<u8>,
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
    /// `munition_hit_effect` and `HP_trail_parent`): true when the key was this companion's.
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
        } else if self.hit_effects.is_some() && reader.is_value(b"HP_trail_parent") {
            self.trail_parent = reader.value_string();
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
    /// The attached-FX, thruster, internal-FX, tractor and trade-lane
    /// items'.
    pub equipment: BTreeMap<u32, EqCompanion>,
    /// Every equipment nickname a record took, for the first-definition
    /// rule.
    taken: std::collections::BTreeSet<u32>,
    /// The solars' `FCliSolar::ShapeName` (`shape_name`, at most 31 bytes,
    /// "DEFAULT_TEXTURE" without one), by the solar's nickname id: the nav
    /// map's object meshes (`CliSolarShapeName`).
    pub solar_shapes: BTreeMap<u32, Vec<u8>>,
    /// The ships' `FCliShip` `pilot_mesh` (+0x64), the `[Simple]` archetype
    /// by the ship archetype's nickname id, for those that name one.
    pub ship_pilots: BTreeMap<u32, u32>,
    /// The solars' `FCliSolar` `open_sound` and `close_sound` (+0x54,
    /// +0x58), by the solar's nickname id.
    pub solar_doors: BTreeMap<u32, DoorSounds>,
    /// The ships' `FCliShip` `bay_doors_open_snd` and
    /// `bay_doors_close_snd` (+0x58, +0x5c), by the ship archetype's
    /// nickname id.
    pub ship_bay_doors: BTreeMap<u32, DoorSounds>,
    /// The dynamic asteroids' `FCliDynamicAsteroid::ParticleEffect`
    /// (`particle_effect`), by the archetype's nickname id, for those that
    /// name one (`bHasParticleEffect`).
    pub dynamic_asteroid_effects: BTreeMap<u32, u32>,
}

/// A solar's or a ship's door sounds, by id (0 for none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoorSounds {
    /// As the doors start to open.
    pub open: u32,
    /// As they start to close.
    pub close: u32,
}

/// `FCliSolar`'s default `shape_name`.
pub const DEFAULT_SOLAR_SHAPE: &[u8] = b"DEFAULT_TEXTURE";

impl CliArchDb {
    /// Every `[Data] equipment` file of `config`, in file order.
    #[must_use]
    pub fn from_config(source: &dyn DataSource, config: &DataConfig) -> Self {
        let mut db = Self::default();
        for entry in &config.entries {
            if entry.key.eq_ignore_ascii_case(b"equipment") {
                db.load_ini(source, &entry.value);
            } else if entry.key.eq_ignore_ascii_case(b"solar")
                && let Some(mut reader) = game_sim::data::open_ini(source, &entry.value)
            {
                db.read_solars(&mut reader);
            } else if entry.key.eq_ignore_ascii_case(b"ships")
                && let Some(mut reader) = game_sim::data::open_ini(source, &entry.value)
            {
                db.read_ship_pilots(&mut reader);
            } else if entry.key.eq_ignore_ascii_case(b"asteroids")
                && let Some(mut reader) = game_sim::data::open_ini(source, &entry.value)
            {
                db.read_dynamic_asteroids(&mut reader);
            }
        }
        db
    }

    /// A solar file's `[Solar]` companions (`FCliSolar::ReadUnknown`): the
    /// `shape_name` (cut to 31 bytes; a key without a value empties it),
    /// the door sounds,
    /// `inherit` taking the donor's (`FCliSolar::Inherit`); a nickname an
    /// earlier section took keeps its first name (`Redefine` leaves it).
    pub fn read_solars(&mut self, reader: &mut IniReader) {
        while reader.read_header() {
            if !reader.is_header(b"Solar") {
                continue;
            }
            let mut nickname = 0;
            let mut shape = DEFAULT_SOLAR_SHAPE.to_vec();
            let mut doors = DoorSounds::default();
            while reader.read_value() {
                if reader.is_value(b"nickname") {
                    nickname = create_id(&reader.value_string());
                } else if reader.is_value(b"inherit") {
                    let donor = create_id(&reader.value_string());
                    if let Some(d) = self.solar_shapes.get(&donor) {
                        shape.clone_from(d);
                        doors = self.solar_doors(donor);
                    }
                } else if reader.is_value(b"open_sound") {
                    doors.open = create_id(&reader.value_string());
                } else if reader.is_value(b"close_sound") {
                    doors.close = create_id(&reader.value_string());
                } else if reader.is_value(b"shape_name") {
                    let mut name = reader.value_string();
                    if let Some(end) = name.iter().position(|&b| b == 0) {
                        name.truncate(end);
                    }
                    name.truncate(0x1f);
                    shape = name;
                }
            }
            if nickname != 0 {
                self.solar_shapes.entry(nickname).or_insert(shape);
                self.solar_doors.entry(nickname).or_insert(doors);
            }
        }
    }

    /// A ship file's `[Ship]` companions' `pilot_mesh` (`FCliShip::ReadUnknown`,
    /// +0x64) and bay door sounds: set where a section names one, `inherit`
    /// taking the donor's; a nickname an earlier section took keeps its
    /// first.
    pub fn read_ship_pilots(&mut self, reader: &mut IniReader) {
        while reader.read_header() {
            if !reader.is_header(b"Ship") {
                continue;
            }
            let mut nickname = 0;
            let mut pilot = None;
            let mut doors = DoorSounds::default();
            while reader.read_value() {
                if reader.is_value(b"nickname") {
                    nickname = create_id(&reader.value_string());
                } else if reader.is_value(b"inherit") {
                    let donor = create_id(&reader.value_string());
                    pilot = self.ship_pilots.get(&donor).copied();
                    doors = self.ship_bay_doors(donor);
                } else if reader.is_value(b"bay_doors_open_snd") {
                    doors.open = create_id(&reader.value_string());
                } else if reader.is_value(b"bay_doors_close_snd") {
                    doors.close = create_id(&reader.value_string());
                } else if reader.is_value(b"pilot_mesh") {
                    pilot = Some(create_id(&reader.value_string()));
                }
            }
            if nickname != 0 {
                self.ship_bay_doors.entry(nickname).or_insert(doors);
            }
            if nickname != 0
                && let Some(pilot) = pilot
            {
                self.ship_pilots.entry(nickname).or_insert(pilot);
            }
        }
    }

    /// An asteroid file's `[DynamicAsteroid]` companions
    /// (`FCliDynamicAsteroid::ReadUnknown`): `particle_effect` sets the
    /// effect, `inherit` takes the donor's (`FCliDynamicAsteroid::Inherit`);
    /// a nickname an earlier section took keeps its first.
    pub fn read_dynamic_asteroids(&mut self, reader: &mut IniReader) {
        while reader.read_header() {
            if !reader.is_header(b"DynamicAsteroid") {
                continue;
            }
            let mut nickname = 0;
            let mut effect = None;
            while reader.read_value() {
                if reader.is_value(b"nickname") {
                    nickname = create_id(&reader.value_string());
                } else if reader.is_value(b"inherit") {
                    let donor = create_id(&reader.value_string());
                    effect = self.dynamic_asteroid_effects.get(&donor).copied();
                } else if reader.is_value(b"particle_effect") {
                    effect = Some(create_id(&reader.value_string()));
                }
            }
            if nickname != 0
                && let Some(effect) = effect
            {
                self.dynamic_asteroid_effects
                    .entry(nickname)
                    .or_insert(effect);
            }
        }
    }

    /// A ship archetype's `pilot_mesh`, `None` when it names none.
    #[must_use]
    pub fn ship_pilot(&self, nickname: u32) -> Option<u32> {
        self.ship_pilots.get(&nickname).copied()
    }

    /// `CliSolarDoorSound`: a solar's door sounds.
    #[must_use]
    pub fn solar_doors(&self, nickname: u32) -> DoorSounds {
        self.solar_doors.get(&nickname).copied().unwrap_or_default()
    }

    /// `CliShipBayDoorSound`: a ship archetype's bay door sounds.
    #[must_use]
    pub fn ship_bay_doors(&self, nickname: u32) -> DoorSounds {
        self.ship_bay_doors
            .get(&nickname)
            .copied()
            .unwrap_or_default()
    }

    /// `CliDynamicAsteroidParticleEffect`: a dynamic asteroid's
    /// `particle_effect`, `None` when it names none.
    #[must_use]
    pub fn dynamic_asteroid_effect(&self, nickname: u32) -> Option<u32> {
        self.dynamic_asteroid_effects.get(&nickname).copied()
    }

    /// `CliSolarShapeName`: a solar's `shape_name`, the default without a
    /// companion.
    #[must_use]
    pub fn solar_shape(&self, nickname: u32) -> &[u8] {
        self.solar_shapes
            .get(&nickname)
            .map_or(DEFAULT_SOLAR_SHAPE, Vec::as_slice)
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

    /// An attached-FX, thruster, internal-FX, tractor or trade-lane item's
    /// companion.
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

    /// `FCliShip`'s `pilot_mesh`: set where a section names one, taken by
    /// `inherit`, none otherwise, and the first definition of a nickname
    /// kept.
    #[test]
    fn the_ships_keep_their_pilot_meshes() {
        let mut reader = IniReader::new();
        assert!(reader.open_memory(
            b"[Ship]\nnickname = fighter\npilot_mesh = generic_pilot\n\
              [Ship]\nnickname = freighter\n\
              [Ship]\nnickname = variant\ninherit = fighter\n\
              [Ship]\nnickname = fighter\npilot_mesh = other\n"
        ));
        let mut db = CliArchDb::default();
        db.read_ship_pilots(&mut reader);
        let pilot = create_id(b"generic_pilot");
        assert_eq!(db.ship_pilot(create_id(b"fighter")), Some(pilot));
        assert_eq!(db.ship_pilot(create_id(b"freighter")), None);
        assert_eq!(db.ship_pilot(create_id(b"variant")), Some(pilot));
    }

    /// `FCliDynamicAsteroid`'s `particle_effect` (neb1's
    /// `DAsteroid_badlands_small1` names `gf_blsmallasteroid`): set where a
    /// section names one, taken by `inherit`, none otherwise, and the first
    /// definition of a nickname kept.
    #[test]
    fn the_dynamic_asteroids_keep_their_particle_effects() {
        let mut reader = IniReader::new();
        assert!(reader.open_memory(
            b"[DynamicAsteroid]\nnickname = small\nparticle_effect = gf_blsmallasteroid\n\
              [DynamicAsteroid]\nnickname = plain\n\
              [DynamicAsteroid]\nnickname = child\ninherit = small\n\
              [DynamicAsteroid]\nnickname = small\nparticle_effect = other\n"
        ));
        let mut db = CliArchDb::default();
        db.read_dynamic_asteroids(&mut reader);
        let effect = create_id(b"gf_blsmallasteroid");
        assert_eq!(
            db.dynamic_asteroid_effect(create_id(b"small")),
            Some(effect)
        );
        assert_eq!(db.dynamic_asteroid_effect(create_id(b"plain")), None);
        assert_eq!(
            db.dynamic_asteroid_effect(create_id(b"child")),
            Some(effect)
        );
    }

    /// `FCliSolar`'s `shape_name`: the default without one, cut to 31
    /// bytes, inherited from a donor, and the first definition of a
    /// nickname kept.
    #[test]
    fn the_solars_keep_their_shape_names() {
        let mut reader = IniReader::new();
        assert!(reader.open_memory(
            b"[Solar]\nnickname = planet_a\nshape_name = NAV_planetA\n\
              [Solar]\nnickname = plain\n\
              [Solar]\nnickname = child\ninherit = planet_a\n\
              [Solar]\nnickname = long\nshape_name = 0123456789012345678901234567890123\n\
              [Solar]\nnickname = planet_a\nshape_name = other\n\
              [Ship]\nnickname = ship\nshape_name = x\n"
        ));
        let mut db = CliArchDb::default();
        db.read_solars(&mut reader);
        assert_eq!(db.solar_shape(create_id(b"planet_a")), b"NAV_planetA");
        assert_eq!(db.solar_shape(create_id(b"plain")), DEFAULT_SOLAR_SHAPE);
        assert_eq!(db.solar_shape(create_id(b"child")), b"NAV_planetA");
        assert_eq!(
            db.solar_shape(create_id(b"long")),
            b"0123456789012345678901234567890"
        );
        assert_eq!(db.solar_shape(create_id(b"ship")), DEFAULT_SOLAR_SHAPE);
        assert_eq!(db.solar_shape(create_id(b"unknown")), DEFAULT_SOLAR_SHAPE);
    }

    fn db(text: &str) -> CliArchDb {
        let mut reader = IniReader::new();
        assert!(reader.open_memory(text.as_bytes()));
        let mut db = CliArchDb::default();
        db.read(&mut reader);
        db
    }

    #[test]
    fn a_shield_generator_keeps_its_hit_effects_and_sounds() {
        let db = db("[ShieldGenerator]\n\
             nickname = gen\n\
             shield_collapse_sound = collapse\n\
             shield_hit_effects = 0, a\n\
             shield_hit_effects = 25.5, b, c\n\
             shield_rebuilt_sound = rebuilt\n");
        let Some(EqCompanion::ShieldGenerator {
            collapse_particle,
            collapse_sound,
            rebuilt_sound,
            hit_effects,
        }) = db.equipment(create_id(b"gen"))
        else {
            panic!("the generator's companion");
        };
        assert_eq!(*collapse_particle, 0);
        assert_eq!(*collapse_sound, create_id(b"collapse"));
        assert_eq!(*rebuilt_sound, create_id(b"rebuilt"));
        assert_eq!(
            hit_effects,
            &vec![
                (0.0, vec![create_id(b"a")]),
                (25.5, vec![create_id(b"b"), create_id(b"c")]),
            ]
        );
    }

    #[test]
    fn a_gun_and_its_munition_keep_their_client_keys() {
        let db = db(
            "[Gun]\nnickname = g\nflash_particle_name = flash\nflash_radius = 15\n\
             light_anim = l_gun01_flash\nturret_sound = turn\nhit_pts = 400\n\
             [Munition]\nnickname = m\nconst_effect = proj\nmunition_hit_effect = hit1\n\
             munition_hit_effect = hit2\none_shot_sound = fire\n\
             HP_trail_parent = HPExhaust\nlifetime = 0.8\n",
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
        assert_eq!(m.trail_parent, b"HPExhaust");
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
             HP_trail_parent = HPExhaust\n\
             [Power]\nnickname = p\n[Gun]\nnickname = p\nflash_radius = 9\n\
             [Mine]\nnickname = mine\nconst_effect = late\n");
        let d = db.launcher(create_id(b"d")).expect("dropper");
        assert_eq!(d.flash_radius, 4.0);
        assert_eq!(d.turret_sound, None);
        assert_eq!(d.light_anim.len(), 31);
        let mine = db.projectile(create_id(b"mine")).expect("mine");
        assert_eq!(mine.hit_effects, None);
        assert!(mine.trail_parent.is_empty());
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
    fn a_trade_lane_keeps_its_effects_and_timings() {
        let db = db("[TradeLane]\nnickname = tl\ntl_ship_enter = enter\n\
             tl_player_travel = tunnel\nsecs_before_enter = 2\nactivation_end = 500\n\
             hit_pts = 10\n");
        let Some(EqCompanion::TradeLane(tl)) = db.equipment(create_id(b"tl")) else {
            panic!("trade lane");
        };
        assert_eq!(tl.ship_enter, create_id(b"enter"));
        assert_eq!(tl.player_travel, create_id(b"tunnel"));
        assert_eq!(tl.ship_exit, 0);
        assert_eq!(tl.secs_before_enter, 2.0);
        assert_eq!(tl.secs_before_exit, 1.0);
        assert_eq!(tl.activation_end, 500.0);
        assert_eq!(tl.activation_start, 600.0);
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
