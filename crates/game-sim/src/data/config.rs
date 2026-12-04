//! The `[Data]` list and the load of every database (`DataConfig::startup`),
//! ported from `CppSource/Common/common_dataconfig.cpp`.
//!
//! `DataConfig::startup` reads every `[Data]` section of the engine INI
//! (`OutpostFrontier.ini`) and, value by value, calls the loader the key
//! names. Several keys may repeat (`equipment`, `goods`, `loadouts`, ...);
//! the order matters, because later files override or extend earlier ones,
//! the string cache keeps the first spelling of a name, and the universe
//! looks up solar archetypes. [`DataConfig`] holds the list; [`GameData::load`]
//! runs it.
//!
//! The C++ reference count (a second `startup` loads nothing) is the
//! caller's business here: a [`GameData`] is loaded once. Every key
//! `DispatchDataValue` knows is dispatched. After the list `startup` loads
//! the AI state graphs (`AI\state_graph.db`, [`crate::ai::state_graph`],
//! P2.5), which intern nothing. Keys `DataConfig` does not dispatch
//! (`fonts`, `sounds`, `effects`, ...) are read by other subsystems and kept
//! in the list.

use neuron_core::hash::eq_ignore_case;

use crate::ai::state_graph::{LoadError, STATE_GRAPH_PATH, StateGraphDb};
use neuron_core::ini::IniReader;

use super::archetype::{ArchetypeDb, LoadCx};
use super::base::BaseDataList;
use super::constants::Constants;
use super::costume::CostumeDescriptions;
use super::fuse::{FuseFiles, PetalDb, WeaponModDb};
use super::goods::{GoodList, GoodsContext};
use super::loadout::LoadoutDb;
use super::new_char::NewCharDb;
use super::reputation::Reputation;
use super::rtc_slider::RtcSlider;
use super::string_cache::StringCache;
use super::universe::{Universe, UniverseCx};
use super::vibe::VibeDb;
use super::{DataSource, Reports, lossy, open_ini};

const SOURCE: &str = "Common\\DataConfig.cpp";

/// One value of a `[Data]` section: the key and its whole value text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataEntry {
    /// The key, as written.
    pub key: Vec<u8>,
    /// The value text (`get_value_string()`).
    pub value: Vec<u8>,
}

/// The loader a `[Data]` key selects, in the order `DispatchDataValue`
/// tests the keys (case-insensitive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataKind {
    /// `universe`: `Universe::Startup`.
    Universe,
    /// `constants`: `ReadConstants`.
    Constants,
    /// `equipment`: `Archetype::LoadEquipment`.
    Equipment,
    /// `solar`: `Archetype::LoadSolar`.
    Solar,
    /// `ships`: `Archetype::LoadShips`.
    Ships,
    /// `asteroids`: `Archetype::LoadAsteroids`.
    Asteroids,
    /// `loadouts`: `Loadout::Load`.
    Loadouts,
    /// `bodyparts`: `LoadBodypartDescriptions`.
    Bodyparts,
    /// `costumes`: `LoadCostumeDescriptions`.
    Costumes,
    /// `bases`: `BaseDataList_load` (the value is not read).
    Bases,
    /// `goods`: `GoodList_load`.
    Goods,
    /// `markets`: `BaseDataList_load_market_data`.
    Markets,
    /// `PetalDB`: `PetalDB_load`.
    PetalDb,
    /// `Groups`: `Reputation::Startup`.
    Groups,
    /// `explosions`: `Archetype::LoadSimples`.
    Explosions,
    /// `fuses`: `FuseDB::AddFuseINIFile`.
    Fuses,
    /// `WeaponModDB`: `WeaponModDB_load`.
    WeaponModDb,
    /// `NewCharDB`: `NewChar::TheDB->Load`.
    NewCharDb,
    /// `RtcSlider`: `RtcSlider::load`.
    RtcSlider,
}

const KINDS: [(&[u8], DataKind); 19] = [
    (b"universe", DataKind::Universe),
    (b"constants", DataKind::Constants),
    (b"equipment", DataKind::Equipment),
    (b"solar", DataKind::Solar),
    (b"ships", DataKind::Ships),
    (b"asteroids", DataKind::Asteroids),
    (b"loadouts", DataKind::Loadouts),
    (b"bodyparts", DataKind::Bodyparts),
    (b"costumes", DataKind::Costumes),
    (b"bases", DataKind::Bases),
    (b"goods", DataKind::Goods),
    (b"markets", DataKind::Markets),
    (b"PetalDB", DataKind::PetalDb),
    (b"Groups", DataKind::Groups),
    (b"explosions", DataKind::Explosions),
    (b"fuses", DataKind::Fuses),
    (b"WeaponModDB", DataKind::WeaponModDb),
    (b"NewCharDB", DataKind::NewCharDb),
    (b"RtcSlider", DataKind::RtcSlider),
];

impl DataKind {
    /// The loader `key` selects, or `None` for a key `DataConfig` ignores.
    #[must_use]
    pub fn of(key: &[u8]) -> Option<Self> {
        KINDS
            .iter()
            .find(|(name, _)| eq_ignore_case(key, name))
            .map(|&(_, kind)| kind)
    }
}

/// Every value of every `[Data]` section, in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataConfig {
    /// The values.
    pub entries: Vec<DataEntry>,
}

impl DataConfig {
    /// The `[Data]` values of an open reader.
    pub fn parse(reader: &mut IniReader) -> Self {
        let mut entries = Vec::new();
        while reader.read_header() {
            if !reader.is_header(b"Data") {
                continue;
            }
            while reader.read_value() {
                entries.push(DataEntry {
                    key: reader.name(),
                    value: reader.value_string(),
                });
            }
        }
        Self { entries }
    }

    /// The list of the engine INI at `path` (read through `source`), or
    /// `None` when it cannot be opened: `startup` then loads nothing.
    pub fn read(source: &dyn DataSource, path: &[u8]) -> Option<Self> {
        open_ini(source, path).map(|mut reader| Self::parse(&mut reader))
    }
}

/// Every database `DataConfig::startup` fills, owned in one place.
#[derive(Clone, Debug, Default)]
pub struct GameData {
    /// The string cache every loader interns through.
    pub strings: StringCache,
    /// `ReadConstants`.
    pub constants: Constants,
    /// The archetype loaders.
    pub archetypes: ArchetypeDb,
    /// `GoodList_load`.
    pub goods: GoodList,
    /// `Loadout::Load`.
    pub loadouts: LoadoutDb,
    /// `Reputation::Startup`.
    pub reputation: Reputation,
    /// `Universe::Startup`.
    pub universe: Universe,
    /// `BaseDataList_load` and the market files.
    pub bases: BaseDataList,
    /// `FuseDB::AddFuseINIFile`.
    pub fuse_files: FuseFiles,
    /// `PetalDB_load`.
    pub petals: PetalDb,
    /// `WeaponModDB_load`.
    pub weapon_mods: WeaponModDb,
    /// `LoadBodypartDescriptions` and `LoadCostumeDescriptions`.
    pub costumes: CostumeDescriptions,
    /// `NewChar::TheDB`.
    pub new_char: NewCharDb,
    /// `RtcSlider::load`.
    pub rtc_slider: RtcSlider,
    /// The static reputation vibes the universe load fills.
    pub vibes: VibeDb,
    /// `pub::StateGraph::LoadFromFile`, after the list (P2.5).
    pub state_graphs: StateGraphDb,
    /// `FDUMP` reports of the load.
    pub reports: Reports,
    /// The load runs at the x87's 24-bit precision, as the C++ client's
    /// load after Direct3D 8's `CreateDevice` and its single-player
    /// in-process server's share of it do: the market prices' products are
    /// rounded to 24 bits (D1150). False for a dedicated server's load and
    /// the oracle's dumps, which run at 53 bits.
    pub x87_single_precision: bool,
}

/// `ProgressCB`: sees each `[Data]` value text; `true` stops the load.
pub type Progress<'a> = dyn FnMut(&[u8]) -> bool + 'a;

/// How a load ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    /// Every value was dispatched (`startup` returns 0).
    Complete,
    /// The progress callback asked to stop (`startup` returns 1).
    Aborted,
}

impl GameData {
    /// The empty databases of a process that has not loaded anything.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `DataConfig::startup` over `config`: each value is dispatched in
    /// order. `progress` is `ProgressCB`: it sees each value text first and
    /// stops the load by returning `true`; that value is not dispatched.
    pub fn load(
        &mut self,
        source: &dyn DataSource,
        config: &DataConfig,
        mut progress: Option<&mut Progress<'_>>,
    ) -> LoadOutcome {
        for entry in &config.entries {
            if let Some(callback) = progress.as_mut()
                && callback(&entry.value)
            {
                self.load_state_graphs(source);
                return LoadOutcome::Aborted;
            }
            if let Some(kind) = DataKind::of(&entry.key) {
                self.dispatch(source, kind, &entry.value);
            }
        }
        self.load_state_graphs(source);
        LoadOutcome::Complete
    }

    /// The state graphs `startup` loads after the list, aborted or not.
    fn load_state_graphs(&mut self, source: &dyn DataSource) {
        let bytes = source.read(STATE_GRAPH_PATH);
        match StateGraphDb::load(bytes.as_deref()) {
            Ok(db) => self.state_graphs = db,
            Err(error) => {
                self.state_graphs = StateGraphDb::default();
                // The reference's source file and line of each report.
                let (line, text) = match error {
                    LoadError::Missing => (
                        0x7d,
                        "pub::StateGraph: unable to load state graph definitions",
                    ),
                    LoadError::BehaviorCount(_) => (
                        0x8d,
                        "pub::StateGraph: state graph definitions don't sync with current behavior \
                         list, need to re-save state_graph.ini",
                    ),
                };
                self.reports
                    .push("Common\\Ai\\pubStateGraph.cpp", line, text);
            }
        }
    }

    /// One `[Data]` value (`DispatchDataValue`).
    pub fn dispatch(&mut self, source: &dyn DataSource, kind: DataKind, value: &[u8]) {
        match kind {
            DataKind::Constants => {
                self.constants.read(source, value, &mut self.reports);
            }
            DataKind::Goods => {
                let mut cx = GoodsContext {
                    strings: &mut self.strings,
                    equipment: &self.archetypes,
                    reports: &mut self.reports,
                };
                self.goods.load(source, value, &mut cx);
            }
            DataKind::Loadouts => {
                let loaded = self.loadouts.load(
                    source,
                    value,
                    &mut self.strings,
                    &self.goods,
                    &mut self.reports,
                );
                if loaded == 0 {
                    self.reports.push(
                        SOURCE,
                        0x8e,
                        format!(
                            "*** WARNING: LOADOUTS file '{}' contains no new definitions.",
                            lossy(value)
                        ),
                    );
                }
            }
            DataKind::Universe => {
                let mut cx = UniverseCx {
                    strings: &mut self.strings,
                    archetypes: &self.archetypes,
                    reputation: &self.reputation,
                    vibes: &mut self.vibes,
                    reports: &mut self.reports,
                };
                self.universe.startup(source, value, &mut cx);
            }
            DataKind::Bases => {
                self.bases = BaseDataList::default();
                self.bases
                    .load(source, &self.universe, &self.strings, &mut self.reports);
            }
            DataKind::Markets => {
                self.bases.load_market_data(
                    source,
                    value,
                    &self.universe,
                    &self.goods,
                    self.x87_single_precision,
                    &mut self.reports,
                );
            }
            DataKind::Fuses => self.fuse_files.add(value),
            DataKind::PetalDb => {
                self.petals
                    .load(source, value, &mut self.strings, &mut self.reports);
            }
            DataKind::WeaponModDb => self.weapon_mods.load(source, value, &mut self.reports),
            DataKind::Groups => {
                self.reputation.startup(source, value);
            }
            DataKind::Equipment => self.archetype_file(source, value, kind, 0x5c, "EQUIPMENT"),
            DataKind::Solar => self.archetype_file(source, value, kind, 0x68, "SOLAR"),
            DataKind::Ships => self.archetype_file(source, value, kind, 0x75, "SHIPS"),
            DataKind::Asteroids => self.archetype_file(source, value, kind, 0x82, "ASTEROIDS"),
            DataKind::Explosions => self.archetype_file(source, value, kind, 0xd3, "Explosion"),
            DataKind::Bodyparts => {
                self.costumes
                    .load_bodyparts(source, value, &mut self.reports);
            }
            DataKind::Costumes => {
                self.costumes
                    .load_costumes(source, value, &mut self.reports);
            }
            DataKind::NewCharDb => {
                self.new_char.load(source, value, &mut self.reports);
            }
            DataKind::RtcSlider => self.rtc_slider.load(source, value, &mut self.reports),
        }
    }
}

impl GameData {
    /// An archetype file, with `DataConfig`'s warning when it adds nothing.
    fn archetype_file(
        &mut self,
        source: &dyn DataSource,
        path: &[u8],
        kind: DataKind,
        line: u32,
        what: &str,
    ) {
        let mut cx = LoadCx {
            strings: &mut self.strings,
            reports: &mut self.reports,
        };
        let db = &mut self.archetypes;
        let added = match kind {
            DataKind::Equipment => db.load_equipment(source, path, &mut cx),
            DataKind::Solar => db.load_solar(source, path, &mut cx),
            DataKind::Ships => db.load_ships(source, path, &mut cx),
            DataKind::Asteroids => db.load_asteroids(source, path, &mut cx),
            _ => db.load_simples(source, path, &mut cx),
        };
        if added == 0 {
            self.reports.push(
                SOURCE,
                line,
                format!(
                    "*** WARNING: {what} file '{}' contains no new definitions.",
                    lossy(path)
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_sections_in_order() {
        let mut reader = IniReader::new();
        assert!(reader.open_memory(
            b"[Data]\nsolar = a.ini\nbases\n[Other]\nx = 1\n[data]\nGOODS = g.ini ; c\n"
        ));
        let config = DataConfig::parse(&mut reader);
        let keys: Vec<&[u8]> = config.entries.iter().map(|e| &e.key[..]).collect();
        assert_eq!(keys, [&b"solar"[..], b"bases", b"GOODS"]);
        assert_eq!(config.entries[2].value, b"g.ini");
        assert_eq!(DataKind::of(b"GOODS"), Some(DataKind::Goods));
        assert_eq!(DataKind::of(b"groups"), Some(DataKind::Groups));
        assert_eq!(DataKind::of(b"fonts"), None);
        assert_eq!(DataKind::of(b"rtcslider"), Some(DataKind::RtcSlider));
    }

    #[test]
    fn progress_can_stop_the_load() {
        struct Nothing;
        impl DataSource for Nothing {
            fn read(&self, _path: &[u8]) -> Option<Vec<u8>> {
                None
            }
        }
        let config = DataConfig {
            entries: vec![
                DataEntry {
                    key: b"constants".to_vec(),
                    value: b"a".to_vec(),
                },
                DataEntry {
                    key: b"constants".to_vec(),
                    value: b"b".to_vec(),
                },
            ],
        };
        let mut seen = Vec::new();
        let mut stop = |value: &[u8]| {
            seen.push(value.to_vec());
            value == b"b"
        };
        let mut data = GameData::new();
        assert_eq!(
            data.load(&Nothing, &config, Some(&mut stop)),
            LoadOutcome::Aborted
        );
        assert_eq!(seen.len(), 2);
    }
}
