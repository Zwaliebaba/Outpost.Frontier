//! The client's asteroid fields at system entry and their billboard rocks
//! (`CliAsteroidCreateAndLoad`, `BillboardEnsureRocks`, `cli_asteroid.cpp`;
//! work package P5.8).
//!
//! `StarSysLoadIni` makes a client field for every `[Asteroids]` section
//! of the system file. A field whose file has `[AsteroidBillboards]` builds
//! its billboard block's rock array once the file is read: each rock draws
//! five `rand()` from the client's shared sequence (its size, then four
//! flips), so the rocks keep that sequence in step with the reference's
//! (D1421). The billboards' draw, the field's cubes, bands and dynamic
//! asteroids are not made here (D1724).

use game_sim::data::asteroid_field::{AsteroidField, FieldCx};
use game_sim::data::universe::Universe;
use game_sim::data::{Reports, open_ini};
use game_sim::object::World;
use neuron_core::id::create_id;
use neuron_core::num::trunc_to_i32_via_i64;
use neuron_core::rng::CrtRand;

use super::asteroid_field::{AsteroidFieldFile, Billboards};

/// The billboards' `rand()` scale, 1/32768.
const RAND_SCALE: f64 = 3.051_757_812_5e-5;

/// 35 degrees in radians, the start distance's view angle.
const START_ANGLE: f64 = 0.610_865_235_328_674_3;

/// `BillboardRandomBool`: a draw over one half.
fn random_bool(rand: &mut CrtRand) -> bool {
    f64::from(rand.rand()) * RAND_SCALE > 0.5
}

/// One rock of the array (`FAsteroidBillboardRock`, 0x20 bytes); its
/// position stays at the origin until the draw places it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BillboardRock {
    /// Half the rock's size, between the `size` bounds.
    pub half_size: f32,
    /// 1.
    pub alpha: f32,
    /// Set.
    pub visible: bool,
    /// The four flips, in the draw order.
    pub flip_u: bool,
    pub flip_v: bool,
    pub swap_axes: bool,
    pub negate_apex: bool,
    /// The rock's index over the count.
    pub phase: f32,
}

/// A field's billboard block (`FAsteroidBillboardBlock`, +0x19c) past its
/// load.
#[derive(Clone, Debug, PartialEq)]
pub struct BillboardBlock {
    /// What `[AsteroidBillboards]` read.
    pub params: Billboards,
    /// The count after the exclusion manager raised it.
    pub count: i32,
    /// The file's count over the raised one; 1 without exclusion zones.
    pub density_scale: f32,
    /// `BillboardSetQuality`'s two scalars.
    pub quality: [f32; 2],
    /// The rocks (`RockCount` of them: the count times the first quality).
    pub rocks: Vec<BillboardRock>,
    /// The near and far start distances and the fade distance
    /// (`Float00`, `Float04`, `Float2C`); the constructor's 2500, 4000
    /// and 700 when `start_dist` is not above 0.
    pub start: [f32; 3],
    /// The fade planes, the far one first (`Float40`, `Float44`).
    pub fade_planes: [f32; 2],
}

/// `BillboardSetQuality`'s scalars for the asteroid detail `detail`.
#[must_use]
pub fn quality(detail: f32) -> [f32; 2] {
    let d = f64::from(detail);
    let a = ((1.0 - d) * 0.25 + d) as f32;
    let b = ((1.0 - d * d) * 0.75 + d * d) as f32;
    [a, b]
}

impl BillboardBlock {
    /// The block as the file left it, at the detail's quality.
    #[must_use]
    pub fn new(params: Billboards, detail: f32) -> Self {
        BillboardBlock {
            count: params.count,
            params,
            density_scale: 1.0,
            quality: quality(detail),
            rocks: Vec::new(),
            start: [2500.0, 4000.0, 700.0],
            fade_planes: [2000.0, 1500.0],
        }
    }

    /// `BillboardEnsureRocks` on a loaded block: the rock array rebuilt
    /// (five draws per rock), then the start distances. A count not above
    /// 0 is reported by the reference and makes no rock.
    pub fn ensure_rocks(&mut self, rand: &mut CrtRand) {
        let rock_count = trunc_to_i32_via_i64(f64::from(self.count) * f64::from(self.quality[0]));
        let [size_min, size_max] = self.params.size;
        let range = f64::from(size_max - size_min);
        let inv_count = f64::from((1.0 / f64::from(rock_count)) as f32);
        self.rocks.clear();
        for index in 0..rock_count.max(0) {
            let half_size =
                ((f64::from(rand.rand()) * range * RAND_SCALE + f64::from(size_min)) * 0.5) as f32;
            let flip_u = random_bool(rand);
            let flip_v = random_bool(rand);
            let swap_axes = random_bool(rand);
            let negate_apex = random_bool(rand);
            self.rocks.push(BillboardRock {
                half_size,
                alpha: 1.0,
                visible: true,
                flip_u,
                flip_v,
                swap_axes,
                negate_apex,
                phase: (f64::from(index) * inv_count) as f32,
            });
        }
        if self.params.start_dist > 0.0 {
            let a = f64::from(self.quality[1]) * f64::from(self.params.start_dist);
            let t = START_ANGLE.tan();
            let r = a * t / (1.0 - t);
            self.start = [
                r as f32,
                (r + a) as f32,
                (r * f64::from(self.params.fade_dist_percent)) as f32,
            ];
        }
    }

    /// `BillboardSetFadePlanes(a, b)`: the larger first.
    pub fn set_fade_planes(&mut self, a: f32, b: f32) {
        self.fade_planes = if a < b { [b, a] } else { [a, b] };
    }
}

/// A client asteroid field (`FCliAsteroid`) as the system entry leaves it.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientAsteroidField {
    /// The field's file, relative to the data.
    pub path: Vec<u8>,
    /// Its zone's id.
    pub zone: u32,
    /// The file as read.
    pub file: AsteroidFieldFile,
    /// The billboard block, when the file has `[AsteroidBillboards]`.
    pub billboards: Option<BillboardBlock>,
    /// The common field's exclusion manager (`ExclusionMgr`), with the
    /// dynamic asteroids' distance `CliAsteroidApplyDetail` sets.
    pub exclusion: Option<game_sim::data::zone::exclusion::AsteroidExclusionZoneMgr>,
    /// `+0xd8`, the exclusion sort's timer: 100 from the constructor, so
    /// the first update sorts.
    pub exclusion_timer: f32,
    /// Each `[DynamicAsteroids]`'s manager, in the file's order.
    pub dynamic: Vec<super::dynamic_asteroids::DynamicAsteroidManager>,
}

/// What the fields of one system entry share: the world's data source and
/// game data, and a copy of the universe whose zone loot the common fields'
/// loads set (the world keeps the server's).
pub struct FieldLoad<'a> {
    pub world: &'a World,
    pub system: u32,
    pub universe: Universe,
    pub reports: Reports,
}

impl ClientAsteroidField {
    /// `CliAsteroidCreateAndLoad(file, zone)` at the asteroid detail
    /// `detail`: `None` for a zone the system does not have (the reference
    /// reports it and loads nothing). The file is read, its common field's
    /// exclusion zones loaded, and its billboards' rocks built from `rand`.
    pub fn load(
        cx: &mut FieldLoad<'_>,
        path: &[u8],
        zone_name: &[u8],
        detail: f32,
        rand: &mut CrtRand,
    ) -> Option<Self> {
        let zone = create_id(zone_name);
        if !cx.universe.zones.contains_key(&zone) {
            return None;
        }
        let source = cx.world.data_source()?;
        let data = cx.world.data();
        let d = f64::from(detail);
        // `CliAsteroidApplyDetail` before the load: `Scale230`.
        let scale = ((1.0 - d) * f64::from(0.65_f32) + d) as f32;
        let file = AsteroidFieldFile::load(source, path);
        let mut billboards = file
            .billboards
            .clone()
            .map(|b| BillboardBlock::new(b, detail));
        // The common field (`CAsteroidField::load` from the file's start):
        // its exclusion manager.
        let mut common = AsteroidField::default();
        common.set_system(cx.system);
        common.set_zone(Some(zone));
        if let Some(mut reader) = open_ini(source, path) {
            let mut fcx = FieldCx {
                universe: &mut cx.universe,
                archetypes: &data.archetypes,
                reports: &mut cx.reports,
            };
            common.load(&mut reader, file.field.cube_size, &mut fcx);
        }
        if let Some(block) = billboards.as_mut() {
            match common.exclusion.as_mut() {
                Some(mgr) => {
                    let old = block.count;
                    let used = block.count.max(mgr.max_billboard_count());
                    block.count = used;
                    block.density_scale = (f64::from(old) / f64::from(used)) as f32;
                    mgr.normalize_billboard_density(used);
                }
                None => block.density_scale = 1.0,
            }
            block.ensure_rocks(rand);
            let fill = (f64::from(file.field.fill_dist) * f64::from(scale)) as f32;
            let far = (f64::from(file.field.cube_size) * 1.25 + f64::from(fill)) as f32;
            block.set_fade_planes(fill, far);
        }
        // `CliAsteroidApplyDetail`'s setters: the dynamic asteroids'
        // exclusion distance, 100.
        let mut exclusion = common.exclusion;
        if let Some(mgr) = exclusion.as_mut() {
            mgr.set_max_dynamicasteroid_exclusion_distance(100.0);
        }
        let dynamic = file
            .dynamic
            .iter()
            .map(|d| {
                super::dynamic_asteroids::DynamicAsteroidManager::new(
                    d.clone(),
                    detail,
                    cx.world,
                    &cx.universe,
                    cx.system,
                    zone,
                )
            })
            .collect();
        Some(ClientAsteroidField {
            path: path.to_vec(),
            zone,
            file,
            billboards,
            exclusion,
            exclusion_timer: 100.0,
            dynamic,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(count: i32, size: [f32; 2]) -> BillboardBlock {
        let params = Billboards {
            count,
            size,
            ..Billboards::default()
        };
        BillboardBlock::new(params, 1.0)
    }

    #[test]
    fn full_detail_keeps_the_count_and_the_start_distance() {
        assert_eq!(quality(1.0), [1.0, 1.0]);
        assert_eq!(quality(0.0), [0.25, 0.75]);
        let mut b = block(4, [100.0, 300.0]);
        let mut rand = CrtRand::with_seed(1);
        b.ensure_rocks(&mut rand);
        assert_eq!(b.rocks.len(), 4);
        // tan(35°) / (1 - tan(35°)) of 1500, then plus 1500, then 0.3 of it.
        let r = 1500.0 * START_ANGLE.tan() / (1.0 - START_ANGLE.tan());
        assert_eq!(
            b.start,
            [
                r as f32,
                (r + 1500.0) as f32,
                (r * f64::from(0.3_f32)) as f32
            ]
        );
        assert_eq!(b.rocks[2].phase, 0.5);
    }

    #[test]
    fn each_rock_draws_its_size_then_four_flips() {
        let mut b = block(2, [100.0, 300.0]);
        let mut rand = CrtRand::with_seed(7);
        let mut expect = CrtRand::with_seed(7);
        b.ensure_rocks(&mut rand);
        for rock in &b.rocks {
            let size = expect.rand();
            assert_eq!(
                rock.half_size,
                ((f64::from(size) * 200.0 * RAND_SCALE + 100.0) * 0.5) as f32
            );
            let flips = [0; 4].map(|_| f64::from(expect.rand()) * RAND_SCALE > 0.5);
            assert_eq!(
                [rock.flip_u, rock.flip_v, rock.swap_axes, rock.negate_apex],
                flips
            );
        }
        assert_eq!(rand.rand(), expect.rand(), "ten draws, no more");
    }

    #[test]
    fn a_count_not_above_zero_makes_no_rock_and_draws_nothing() {
        let mut b = block(0, [1.0, 2.0]);
        let mut rand = CrtRand::with_seed(3);
        b.ensure_rocks(&mut rand);
        assert!(b.rocks.is_empty());
        assert_eq!(rand.rand(), CrtRand::with_seed(3).rand());
    }

    #[test]
    fn the_fade_planes_keep_the_far_one_first() {
        let mut b = block(1, [1.0, 2.0]);
        b.set_fade_planes(1200.0, 1700.0);
        assert_eq!(b.fade_planes, [1700.0, 1200.0]);
        b.set_fade_planes(9.0, 3.0);
        assert_eq!(b.fade_planes, [9.0, 3.0]);
    }
}
