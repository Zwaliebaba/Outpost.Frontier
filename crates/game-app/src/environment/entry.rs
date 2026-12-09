//! The environment a system entry makes from the system file's
//! `[Asteroids]` and `[Nebula]` sections (`StarSysLoadIni`; work package
//! P5.8): the client's asteroid fields with their billboards' rocks
//! (`CliAsteroidCreateAndLoad`) and the nebulae's local clouds with their
//! puffs (`FNebulaEffect::Load`'s `[Clouds]`), in the file's order, which is
//! the order their draws take from the client's shared `rand` (D1421).
//!
//! The nebulae themselves (their fog, exclusion zones and draw) are the
//! space state's, made at its first frame from the same file
//! ([`super::fields::system_nebulae`]); only their clouds' puff tables are
//! made here (D1724).

use game_sim::data::Reports;
use game_sim::object::World;
use neuron_core::id::create_id;
use neuron_core::rng::CrtRand;

use super::billboards::{ClientAsteroidField, FieldLoad};
use super::clouds::NebulaClouds;
use super::nebula::NebulaFile;
use crate::star_system::{FieldSection, StarSystemFile};

/// A nebula's local clouds, made at the system entry.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryNebula {
    /// The nebula's file, relative to the data.
    pub path: Vec<u8>,
    /// Its zone's id.
    pub zone: u32,
    /// Each `[Clouds]` section's puff table, in the file's order.
    pub clouds: Vec<NebulaClouds>,
    /// `NebulaRebuild`'s bolt anchors, placed on the zone's surface.
    pub anchors: Vec<super::nebula::BoltAnchor>,
    /// The nebula's `[Exterior]` (its shapes, colour and fill shape), with
    /// the shape weights normalised by the rebuild.
    pub exterior: super::nebula::Exterior,
    /// `NebulaRebuild`'s `+0xb8`: the exterior's base alpha at the detail.
    pub base_alpha: f32,
    /// The nebula file's `[TexturePanels]` shape files, whose shapes the
    /// exterior names (`NebulaShapes`).
    pub shape_files: Vec<Vec<u8>>,
}

/// The client's asteroid fields (`cli_asteroid.cpp`'s registry) and the
/// nebulae's clouds of the active system, with the two detail options they
/// are made at.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryFields {
    /// `AsteroidDetailScalar`: the `Asteroids` option's last applied value;
    /// 1 before it is applied.
    pub asteroid_detail: f32,
    /// `G_NebulaDetail`: the `Nebula` option's last applied value; 1 before
    /// it is applied.
    pub nebula_detail: f32,
    /// The asteroid fields, in the file's order (a field whose zone is
    /// missing is reported by the reference and loads nothing; it is not
    /// kept here).
    pub fields: Vec<ClientAsteroidField>,
    /// The nebulae, in the file's order (one whose zone is missing is left
    /// out, as [`super::fields::system_nebulae`] leaves it, D1704).
    pub nebulae: Vec<EntryNebula>,
    /// The system file's `[Archetype]` entries, for the client's sounds to
    /// take (`StarSysLoadIni`'s `snd` and `voice` preloads,
    /// [`crate::system_preloads`]).
    pub preloads: Vec<crate::star_system::Preload>,
    /// The oracle's run is on: the files read are kept in [`Self::read`].
    pub record: bool,
    /// The asteroid field and nebula files read since the last take, in
    /// order (`OracleOnAsteroidFieldRead`, `OracleOnNebulaRead`).
    pub read: Vec<EntryFileRead>,
}

/// A file the entry read, for the oracle's `asteroidfield` and `nebula`
/// records: its data-relative path and what it gave.
#[derive(Clone, Debug, PartialEq)]
pub enum EntryFileRead {
    Asteroids(Vec<u8>, super::asteroid_field::AsteroidFieldFile),
    Nebula(Vec<u8>, NebulaFile),
}

impl Default for EntryFields {
    fn default() -> Self {
        EntryFields {
            asteroid_detail: 1.0,
            nebula_detail: 1.0,
            fields: Vec::new(),
            nebulae: Vec::new(),
            preloads: Vec::new(),
            record: false,
            read: Vec::new(),
        }
    }
}

/// An option's applied value, when it was applied (-1 marks "never").
fn applied(value: Option<f32>) -> Option<f32> {
    value.filter(|v| *v >= 0.0)
}

impl EntryFields {
    /// The details from the `Asteroids` and `Nebula` options' applied
    /// values (`CliAsteroidApplyGlobalDetail`, `NebulaApplyGlobalDetail`);
    /// one not yet applied keeps its detail.
    pub fn set_details(&mut self, asteroids: Option<f32>, nebula: Option<f32>) {
        if let Some(v) = applied(asteroids) {
            self.asteroid_detail = v;
        }
        if let Some(v) = applied(nebula) {
            self.nebula_detail = v;
        }
    }

    /// Drops the system's fields and clouds (`StarSysLeave`).
    pub fn clear(&mut self) {
        self.fields.clear();
        self.nebulae.clear();
    }

    /// `StarSysLoadIni`'s `[Asteroids]` and `[Nebula]` sections in the
    /// file's order: each field made (`CliAsteroidCreateAndLoad`) and each
    /// nebula's clouds built (`FNebulaEffect::Load`), their draws taken from
    /// `rand`. The fields of an earlier system are dropped.
    pub fn load_system(
        &mut self,
        world: &World,
        system: u32,
        file: &StarSystemFile,
        rand: &mut CrtRand,
    ) {
        self.clear();
        let Some(source) = world.data_source() else {
            return;
        };
        let mut cx = FieldLoad {
            world,
            system,
            universe: world.data().universe.clone(),
            reports: Reports::default(),
        };
        for section in &file.fields {
            match *section {
                FieldSection::Asteroids(i) => {
                    let Some(s) = file.asteroids.get(i) else {
                        continue;
                    };
                    // The field's file is read once its zone is found.
                    if self.record && cx.universe.zones.contains_key(&create_id(&s.zone)) {
                        self.read.push(EntryFileRead::Asteroids(
                            s.file.clone(),
                            super::asteroid_field::AsteroidFieldFile::load(source, &s.file),
                        ));
                    }
                    if let Some(field) = ClientAsteroidField::load(
                        &mut cx,
                        &s.file,
                        &s.zone,
                        self.asteroid_detail,
                        rand,
                    ) {
                        self.fields.push(field);
                    }
                }
                FieldSection::Nebula(i) => {
                    let Some(s) = file.nebulae.get(i) else {
                        continue;
                    };
                    let zone = create_id(&s.zone);
                    if !cx.universe.zones.contains_key(&zone) {
                        continue;
                    }
                    // Each `[Clouds]`: constructed, `SetDetail`, then the
                    // parse's rebuild.
                    let nebula = NebulaFile::load(source, &s.file);
                    if self.record {
                        self.read
                            .push(EntryFileRead::Nebula(s.file.clone(), nebula.clone()));
                    }
                    let mut exterior = nebula.exterior;
                    let clouds = nebula
                        .clouds
                        .into_iter()
                        .map(|c| NebulaClouds::build(c, self.nebula_detail, rand))
                        .collect();
                    // `Load`'s end: `NebulaRebuild`, after the sections'
                    // clouds (PT35).
                    let mut anchors = exterior.rebuild_anchors(self.nebula_detail, rand);
                    let base_alpha = exterior.base_alpha(self.nebula_detail);
                    if let Some(z) = cx.universe.zones.get(&zone) {
                        exterior.place_anchors(&mut anchors, self.nebula_detail, z.pos, |p| {
                            z.surface_point(p)
                        });
                    }
                    self.nebulae.push(EntryNebula {
                        path: s.file.clone(),
                        zone,
                        clouds,
                        anchors,
                        exterior,
                        base_alpha,
                        shape_files: nebula.texture_panels,
                    });
                }
            }
        }
    }

    /// The rocks of every field.
    #[must_use]
    pub fn rock_count(&self) -> usize {
        self.fields
            .iter()
            .filter_map(|f| f.billboards.as_ref())
            .map(|b| b.rocks.len())
            .sum()
    }

    /// The puffs of every nebula's clouds.
    #[must_use]
    pub fn puff_count(&self) -> usize {
        self.nebulae
            .iter()
            .flat_map(|n| &n.clouds)
            .map(|c| c.puffs.len())
            .sum()
    }
}
