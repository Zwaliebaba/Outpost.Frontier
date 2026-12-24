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
use game_sim::data::universe::Universe;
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
    /// `high_detail_textures`' applied value; 1 without the options.
    pub texture_detail: f32,
    /// The solars' planet rings, in the order they were made (D1730).
    pub rings: Vec<super::planet_ring::PlanetRing>,
    /// The system file's `[Archetype]` entries, for the client's sounds to
    /// take (`StarSysLoadIni`'s `snd` and `voice` preloads,
    /// [`crate::system_preloads`]).
    pub preloads: Vec<crate::star_system::Preload>,
    /// The archetypes of the system file's `[Object]` sections, whose
    /// material files load first (`PreloadSystemObjectArchetypes`,
    /// [`crate::effect_refs`]).
    pub solars: Vec<u32>,
    /// The oracle's run is on: the files read are kept in [`Self::read`].
    pub record: bool,
    /// The asteroid field and nebula files read since the last take, in
    /// order (`OracleOnAsteroidFieldRead`, `OracleOnNebulaRead`).
    pub read: Vec<EntryFileRead>,
    /// The engine meshes of the fields dropped since the last take (the
    /// merged cube meshes and the dynamic rocks'), for the caller to
    /// destroy: a field owns its copy in the reference
    /// (`CliAsteroidDestruct`, `CliDynamicAsteroidDestroy`).
    pub dropped_meshes: Vec<neuron_client::engine::field_mesh::FieldMeshId>,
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
            texture_detail: 1.0,
            rings: Vec::new(),
            preloads: Vec::new(),
            solars: Vec::new(),
            record: false,
            read: Vec::new(),
            dropped_meshes: Vec::new(),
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

    /// `FindPerfOptionByIds(0x658)->Applied` for the planet rings, which
    /// read it at each load, the space entry's and each jump's; `None`
    /// without the option keeps the value.
    pub fn set_texture_detail(&mut self, applied: Option<f32>) {
        if let Some(applied) = applied {
            self.texture_detail = applied;
        }
    }

    /// `CliAsteroidApplyGlobalDetail(detail)` after the system entry: the
    /// detail kept and every field's `CliAsteroidApplyDetail`, in order,
    /// its draws from `rand` (the camera's cut is the caller's).
    pub fn apply_asteroid_detail(
        &mut self,
        detail: f32,
        mut world: Option<&mut World>,
        rand: &mut CrtRand,
    ) {
        self.asteroid_detail = detail;
        for field in &mut self.fields {
            field.apply_detail(detail, world.as_deref_mut(), rand);
        }
    }

    /// `NebulaApplyGlobalDetail(detail)` for the nebulae the space state
    /// has not taken yet: the detail kept and each nebula's clouds and
    /// exterior rebuilt, in order, from `rand` (once the space state has
    /// made its nebulae, [`super::fields::SpaceNebula::apply_detail`]).
    pub fn apply_nebula_detail(&mut self, detail: f32, universe: &Universe, rand: &mut CrtRand) {
        self.nebula_detail = detail;
        for n in &mut self.nebulae {
            for clouds in &mut n.clouds {
                clouds.apply_detail(detail, rand);
            }
            if let Some(zone) = universe.zones.get(&n.zone) {
                super::exterior::rebuild(
                    &mut n.exterior,
                    &mut n.anchors,
                    &mut n.base_alpha,
                    detail,
                    zone,
                    rand,
                );
            }
        }
    }

    /// Each field's zone with the fill distance and empty-cube frequency
    /// its common field takes (`CliAsteroidCreateAndLoad`'s
    /// `set_fill_dist(ftol(fill * Scale230))` and `set_empty_freq`, the fill
    /// again at each `CliAsteroidApplyDetail`), at the current asteroid
    /// detail. The world's fields take them: in single player the server's
    /// walk fills these (the shared `CmnAsteroid` registry; PT57), on a
    /// remote server the client's own (PT242). A field whose file did not open (`Flag2C` 0) sets nothing.
    #[must_use]
    pub fn common_fills(&self) -> Vec<(u32, i32, f32)> {
        let d = f64::from(self.asteroid_detail);
        let scale = ((1.0 - d) * f64::from(0.65_f32) + d) as f32;
        self.fields
            .iter()
            .filter(|f| f.file.opened)
            .map(|f| {
                let (fill, empty) = super::billboards::common_fill(&f.file, scale);
                (f.zone, fill, empty)
            })
            .collect()
    }

    /// A solar's `ring = <zone>, <file>` (`FClientSolarGameobj::ReadIni`,
    /// `TexturePanelsCreate()->Load`). A zone the system does not have
    /// makes no ring; the reference would read a null one. Its dust draws
    /// from `rand`.
    pub fn load_ring(&mut self, world: &World, zone: &[u8], file: &[u8], rand: &mut CrtRand) {
        let (Some(source), Some(zone)) = (
            world.data_source(),
            world.data().universe.zones.get(&create_id(zone)),
        ) else {
            return;
        };
        self.rings.push(super::planet_ring::PlanetRing::load(
            source,
            file,
            zone,
            self.texture_detail,
            rand,
        ));
    }

    /// `CliDynamicAsteroidReleaseSlots` for every manager, as its field
    /// goes with the system (`CliAsteroidDestroyAll`): the small rocks
    /// around the camera leave the world, where the server's unload has not
    /// taken them. Before [`Self::clear`].
    pub fn release_rocks(&mut self, world: &mut World) {
        for manager in self.fields.iter_mut().flat_map(|f| &mut f.dynamic) {
            manager.release(world);
            manager.placed.clear();
        }
    }

    /// Drops the system's fields, clouds and planet rings
    /// (`StarSysLeave`).
    pub fn clear(&mut self) {
        let meshes = self.fields.iter().flat_map(|f| {
            f.cube_mesh
                .flatten()
                .into_iter()
                .chain(f.dynamic.iter().filter_map(|m| m.mesh.flatten()))
        });
        self.dropped_meshes.extend(meshes);
        self.rings.clear();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::asteroid_field::AsteroidFieldFile;

    fn field(zone: u32, fill: i32, opened: bool) -> ClientAsteroidField {
        let mut file = AsteroidFieldFile {
            opened,
            ..AsteroidFieldFile::default()
        };
        file.field.fill_dist = fill;
        file.field.empty_cube_frequency = 0.25;
        ClientAsteroidField {
            path: b"f.ini".to_vec(),
            zone,
            file,
            billboards: None,
            exclusion: None,
            exclusion_timer: 100.0,
            dynamic: Vec::new(),
            band: None,
            exclusion_bands: Vec::new(),
            band_zone: None,
            common: game_sim::object::field::FieldRuntime::new(
                game_sim::data::asteroid_field::AsteroidField::default(),
            ),
            field_zone: None,
            detail_scale: 1.0,
            cube_rocks: Vec::new(),
            cube_mesh: None,
            nebula: None,
            rocks: Default::default(),
        }
    }

    #[test]
    fn the_common_fields_take_the_fill_at_the_asteroid_detail() {
        // PT57: `ftol(fill * Scale230)`, `Scale230 = (1 - d) * 0.65 + d`;
        // a field whose file did not open sets nothing.
        let mut entry = EntryFields {
            fields: vec![field(7, 1500, true), field(8, 1200, false)],
            ..EntryFields::default()
        };
        entry.asteroid_detail = 0.0;
        assert_eq!(entry.common_fills(), [(7, 974, 0.25)]);
        entry.asteroid_detail = 1.0;
        assert_eq!(entry.common_fills(), [(7, 1500, 0.25)]);
        entry.asteroid_detail = 0.5;
        // (1 - 0.5) * 0.65 + 0.5 = 0.825 (as a float), 1500 * that.
        assert_eq!(entry.common_fills(), [(7, 1237, 0.25)]);
    }

    #[test]
    fn a_field_is_near_by_its_own_fill_distance() {
        // PT241: `near_field`'s margin is (cube + fill) * 1.74 with the fill
        // at the asteroid detail. A field whose file did not open keeps the
        // constructor's 1000.
        use game_sim::data::zone::{Zone, ZoneShape};
        use neuron_core::math::Vector;
        let mut zone = Zone::new(7);
        zone.shape = ZoneShape::Sphere;
        zone.size = Vector::new(10_000.0, 0.0, 0.0);
        let mut rand = CrtRand::with_seed(1);
        let mut near = |opened, detail, beyond: f32| {
            let mut f = field(7, 3000, opened);
            f.common.field.cube_size = 400;
            f.apply_detail(detail, None, &mut rand);
            f.common
                .near_field(Some(&zone), Vector::new(10_000.0 + beyond, 0.0, 0.0))
        };
        // (400 + 3000) * 1.74 = 5916, and with 1000 it is 2436.
        assert!(near(true, 1.0, 5900.0) && !near(true, 1.0, 5930.0));
        // At detail 0 the fill is 1950: 4089.
        assert!(near(true, 0.0, 4080.0) && !near(true, 0.0, 4100.0));
        assert!(near(false, 1.0, 2430.0) && !near(false, 1.0, 2450.0));
    }
}
