//! The debris archetypes (`FDebrisArch`, the `[Debris]` sections of the
//! `[Data] debris` files; `Client\space\Debris.cpp`, ported in
//! `client_debris.cpp`; work package P5.6): how long a piece of debris
//! lives, whether it explodes or vanishes at its end, its trail and its
//! drag. An explosion draws one by weight for each piece it makes
//! (`PickExplosionDebrisArch`); an unknown name takes the default record.

use std::collections::BTreeMap;

use game_sim::data::DataSource;
use game_sim::data::config::DataConfig;
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::math::Vector;

/// `Client\space\Debris.cpp`, for the reports.
const DEBRIS_CPP: &str = "Client\\space\\Debris.cpp";

/// What a piece of debris does at its end (`death_method`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeathMethod {
    /// 0, `exploding`: its `explosion` goes off.
    Exploding,
    /// 1, `vanishing` (the default): it disappears.
    Vanishing,
}

/// `FDebrisArch`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DebrisArch {
    /// `lifetime`'s minimum (0 by default).
    pub lifetime_min: f32,
    /// Its maximum (`FLT_MAX` by default; the minimum when one value is
    /// given or the second is below the first).
    pub lifetime_max: f32,
    /// `death_method`.
    pub death_method: DeathMethod,
    /// `explosion`'s id, 0 for none.
    pub explosion: u32,
    /// `trail`'s effect id, 0 for none.
    pub trail: u32,
    /// `linear_drag`.
    pub linear_drag: f32,
    /// `angular_drag`.
    pub angular_drag: Vector,
}

impl Default for DebrisArch {
    /// `FDebrisArch::FDebrisArch`, also the default record
    /// (`GetDefaultDebrisArch`).
    fn default() -> Self {
        Self {
            lifetime_min: 0.0,
            lifetime_max: f32::MAX,
            death_method: DeathMethod::Vanishing,
            explosion: 0,
            trail: 0,
            linear_drag: 0.0,
            angular_drag: Vector::ZERO,
        }
    }
}

/// `G_DebrisArchDb` and `G_DefaultDebrisArch`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DebrisArchDb {
    /// The records by nickname id.
    pub records: BTreeMap<u32, DebrisArch>,
    /// The default record.
    pub default: DebrisArch,
    /// The loader's FDUMP lines, in order.
    pub reports: Vec<String>,
}

impl DebrisArchDb {
    /// Every `[Data] debris` file of `config`, in file order.
    #[must_use]
    pub fn from_config(source: &dyn DataSource, config: &DataConfig) -> Self {
        let mut db = Self::default();
        for entry in &config.entries {
            if entry.key.eq_ignore_ascii_case(b"debris") {
                db.load_ini(source, &entry.value, false);
            }
        }
        db
    }

    /// `LoadDebrisArchFile(path, quiet)`: the `[Debris]` sections of one
    /// file; the records it added. A file that does not open is reported.
    pub fn load_ini(&mut self, source: &dyn DataSource, path: &[u8], quiet: bool) -> usize {
        let before = self.records.len();
        match game_sim::data::open_ini(source, path) {
            Some(mut reader) => {
                while reader.read_header() {
                    if reader.is_header(b"Debris") {
                        self.read(&mut reader, quiet);
                    }
                }
            }
            None => self.reports.push(format!(
                "{DEBRIS_CPP}(327) : *** WARNING: Failed to open debris file[{}].",
                String::from_utf8_lossy(path)
            )),
        }
        self.records.len() - before
    }

    /// `ReadDebrisArch(reader, quiet)`: one section; false for a section
    /// without a nickname, and for a nickname already taken (the first
    /// record stays, and the reference warns unless `quiet`).
    pub fn read(&mut self, reader: &mut IniReader, quiet: bool) -> bool {
        let mut arch = DebrisArch::default();
        let mut nickname: Option<(u32, Vec<u8>)> = None;
        while reader.read_value() {
            if reader.is_value(b"nickname") {
                let name = reader.value_string();
                nickname = Some((create_id(&name), name));
            } else if reader.is_value(b"trail") {
                arch.trail = create_id(&reader.value_string());
            } else if reader.is_value(b"lifetime") {
                arch.lifetime_min = reader.value_float(0) as f32;
                arch.lifetime_max = if reader.is_value_empty(1) {
                    arch.lifetime_min
                } else {
                    let second = reader.value_float(1) as f32;
                    if second < arch.lifetime_min {
                        arch.lifetime_min
                    } else {
                        second
                    }
                };
            } else if reader.is_value(b"explosion") {
                arch.explosion = create_id(&reader.value_string());
            } else if reader.is_value(b"death_method") {
                let method = reader.value_string();
                if method.eq_ignore_ascii_case(b"exploding") {
                    arch.death_method = DeathMethod::Exploding;
                } else if method.eq_ignore_ascii_case(b"vanishing") {
                    arch.death_method = DeathMethod::Vanishing;
                }
            } else if reader.is_value(b"linear_drag") {
                arch.linear_drag = reader.value_float(0) as f32;
            } else if reader.is_value(b"angular_drag") {
                let z = reader.value_float(2) as f32;
                let y = reader.value_float(1) as f32;
                let x = reader.value_float(0) as f32;
                arch.angular_drag = Vector::new(x, y, z);
            }
        }
        let Some((id, name)) = nickname.filter(|(id, _)| *id != 0) else {
            return false;
        };
        if self.records.contains_key(&id) {
            if !quiet {
                self.reports.push(format!(
                    "{DEBRIS_CPP}(248) : *** WARNING: Duplicate [Debris] name({}).  First \
                     overwritten with second!",
                    String::from_utf8_lossy(&name)
                ));
            }
            return false;
        }
        self.records.insert(id, arch);
        true
    }

    /// `FindDebrisArch(nickname)`.
    #[must_use]
    pub fn find(&self, nickname: u32) -> Option<&DebrisArch> {
        self.records.get(&nickname)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(text: &str) -> DebrisArchDb {
        let mut reader = IniReader::new();
        assert!(reader.open_memory(text.as_bytes()));
        let mut db = DebrisArchDb::default();
        while reader.read_header() {
            if reader.is_header(b"Debris") {
                db.read(&mut reader, false);
            }
        }
        db
    }

    #[test]
    fn a_record_reads_with_its_rules() {
        let db = db(
            "[Debris]\nnickname = d\ndeath_method = Exploding\nlifetime = 2, 1\n\
             linear_drag = 0.5\nangular_drag = 1, 2, 3\ntrail = t\nexplosion = e\n\
             [Debris]\nnickname = one\nlifetime = 4\ndeath_method = other\n\
             [Debris]\ntrail = nameless\n\
             [Debris]\nnickname = d\nlifetime = 9\n",
        );
        let d = db.find(create_id(b"d")).expect("d");
        assert_eq!(d.death_method, DeathMethod::Exploding);
        assert_eq!(
            (d.lifetime_min, d.lifetime_max),
            (2.0, 2.0),
            "max below min"
        );
        assert_eq!(d.linear_drag, 0.5);
        assert_eq!(d.angular_drag, Vector::new(1.0, 2.0, 3.0));
        assert_eq!(d.trail, create_id(b"t"));
        assert_eq!(d.explosion, create_id(b"e"));
        let one = db.find(create_id(b"one")).expect("one");
        assert_eq!((one.lifetime_min, one.lifetime_max), (4.0, 4.0));
        assert_eq!(
            one.death_method,
            DeathMethod::Vanishing,
            "an unknown method leaves it"
        );
        assert_eq!(db.records.len(), 2, "no nameless record, the first d stays");
        assert_eq!(db.reports.len(), 1, "the duplicate is reported");
        assert_eq!(db.default.lifetime_max, f32::MAX);
    }
}
