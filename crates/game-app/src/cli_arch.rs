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
const SECTIONS: [(&[u8], Kind); 6] = [
    (b"Gun", Kind::Gun),
    (b"MineDropper", Kind::Launcher),
    (b"CounterMeasureDropper", Kind::Launcher),
    (b"Munition", Kind::Munition),
    (b"Mine", Kind::Projectile),
    (b"CounterMeasure", Kind::Projectile),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Gun,
    Launcher,
    Munition,
    Projectile,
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
            while reader.read_value() {
                if reader.is_value(b"nickname") {
                    nickname = create_id(&reader.value_string());
                } else if let Some(l) = launcher.as_mut() {
                    l.read(reader);
                } else if let Some(p) = projectile.as_mut() {
                    p.read(reader);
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
        }
    }

    /// A launcher's companion.
    #[must_use]
    pub fn launcher(&self, nickname: u32) -> Option<&LauncherCompanion> {
        self.launchers.get(&nickname)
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
}
