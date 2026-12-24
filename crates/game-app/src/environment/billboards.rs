//! The client's asteroid fields at system entry and their billboard rocks
//! (`CliAsteroidCreateAndLoad`, `BillboardEnsureRocks`, `cli_asteroid.cpp`;
//! work package P5.8).
//!
//! `StarSysLoadIni` makes a client field for every `[Asteroids]` section
//! of the system file. A field whose file has `[AsteroidBillboards]` builds
//! its billboard block's rock array once the file is read: each rock draws
//! five `rand()` from the client's shared sequence (its size, then four
//! flips), so the rocks keep that sequence in step with the reference's
//! (D1421). The rocks' placement and fade are made here
//! ([`BillboardBlock::place_and_fade`]), their triangles in
//! [`super::billboard_draw`]; the field's cubes and bands are not made
//! (D1724), its dynamic asteroids are [`super::dynamic_asteroids`]'.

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
    /// Its position (`Pos`): the origin until the draw places it.
    pub pos: [f32; 3],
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
    /// `Up`: (0, 1, 0) from the constructor, then each draw's frame.
    pub up: [f32; 3],
    /// `BillboardApplyTints`: `color_shift` times the field's diffuse,
    /// capped at 1 (`TintedDiffuse`); 1 before the tints.
    pub tinted_diffuse: [f32; 3],
    /// The field's ambient capped at 1 (`TintedAmbient`); 1 before.
    pub tinted_ambient: [f32; 3],
    /// `MaxLights`: 4.
    pub max_lights: i32,
    /// The last draw's `Right` (`normalise(Forward x Up)`).
    pub right: [f32; 3],
    /// The shape's frame-0 texture (`TexShapeGetGpuHandle(Shape, 0)`),
    /// once the field's shapes are loaded: `Some(None)` for a shape not
    /// found.
    pub texture: Option<Option<u32>>,
    /// The rocks were placed this frame (`BillboardDraw` ran past its
    /// gates).
    pub placed: bool,
    /// Which of `BillboardDraw`'s gates the last placement stopped at, for
    /// the port-only `bbdraw` record: [`GATE_PLACED`] when it ran.
    pub gate: u8,
    /// The camera's distance from the zone's centre at the last
    /// placement (-1 without the zone), for the same record.
    pub zone_distance: f32,
}

/// The rocks were placed.
pub const GATE_PLACED: u8 = 0;
/// `ASTEROIDS` is off.
pub const GATE_ASTEROIDS_OFF: u8 = 1;
/// `ASTEROID_EXT` is 1 or less.
pub const GATE_ASTEROID_EXT: u8 = 2;
/// `[EFFECTS]` is off.
pub const GATE_EFFECTS_OFF: u8 = 3;
/// The camera is not near the field's zone (`BillboardNearCamera`).
pub const GATE_FAR: u8 = 4;
/// No placement ran (no camera, no world, or the jump tunnel).
pub const GATE_NOT_RUN: u8 = 5;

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
            up: [0.0, 1.0, 0.0],
            tinted_diffuse: [1.0; 3],
            tinted_ambient: [1.0; 3],
            max_lights: 4,
            right: [1.0, 0.0, 0.0],
            texture: None,
            placed: false,
            gate: GATE_NOT_RUN,
            zone_distance: -1.0,
        }
    }

    /// `BillboardApplyTints(diffuse, ambient)`: the field's tints as the
    /// `[AsteroidBillboards]` section is read, each capped at 1, the
    /// diffuse times `color_shift`.
    pub fn apply_tints(&mut self, diffuse: [f32; 3], ambient: [f32; 3]) {
        let cap = |v: f32| if v < 1.0 { v } else { 1.0 };
        for i in 0..3 {
            self.tinted_diffuse[i] =
                cap((f64::from(self.params.color_shift[i]) * f64::from(diffuse[i])) as f32);
            self.tinted_ambient[i] = cap(ambient[i]);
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
                pos: [0.0; 3],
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

    /// `BillboardNearCamera(block, camera)` with the field's zone: within
    /// the zone's radius plus `(start[1] + start[0]) * 1.25` of its centre,
    /// and then within that margin of its surface along the line to it;
    /// true without a zone.
    #[must_use]
    pub fn near_camera(&self, zone: Option<&game_sim::data::zone::Zone>, camera: [f32; 3]) -> bool {
        let Some(zone) = zone else {
            return true;
        };
        let margin = (f64::from(self.start[1] + self.start[0]) * 1.25) as f32;
        let d = [0, 1, 2].map(|i| {
            let c = [zone.pos.x, zone.pos.y, zone.pos.z][i];
            (f64::from(camera[i]) - f64::from(c)) as f32
        });
        let reach = f64::from(zone.radius()) + f64::from(margin);
        let dist_sq = (f64::from(d[0]) * f64::from(d[0]) + f64::from(d[2]) * f64::from(d[2]))
            + f64::from(d[1]) * f64::from(d[1]);
        if dist_sq > reach * reach {
            return false;
        }
        let dist = (f64::from(dist_sq as f32)).sqrt() as f32;
        let inv = f64::from(1.0_f32) / f64::from(dist);
        let dir = neuron_core::math::Vector::new(
            (f64::from(d[0]) * inv) as f32,
            (f64::from(d[1]) * inv) as f32,
            (f64::from(d[2]) * inv) as f32,
        );
        f64::from(dist) - zone.radius_along(dir) <= f64::from(margin)
    }

    /// `BillboardDraw`'s placement of the rocks (`asteroid_billboard.cpp`,
    /// the opaque pass), the part that draws from `rand`: the rock sphere's
    /// centre `start[1]` along the camera's view; on a hard cut every rock
    /// anywhere inside the sphere of radius `start[0]`
    /// (`random_inside_sphere`, three draws); otherwise a rock beyond the
    /// radius squared plus 10 put back on the sphere's surface
    /// (`random_on_unit_sphere`, two draws), without a zone or exclusion
    /// manager ([`Self::place_and_fade`]). No rocks (or a block without a
    /// shape, `has_shape`) place nothing.
    pub fn place_rocks(
        &mut self,
        camera_pos: [f32; 3],
        orientation: &[f32; 9],
        cut: bool,
        has_shape: bool,
        rand: &mut CrtRand,
    ) {
        self.place_and_fade(camera_pos, orientation, cut, has_shape, None, None, rand);
    }

    /// `BillboardDraw`'s opaque-pass loop (`asteroid_billboard.cpp`): the
    /// placement above, then each rock's visibility and fade.
    ///
    /// - On a cut, a rock outside the zone (immersion exactly 0) is
    ///   hidden; otherwise it is shown, and with an exclusion manager
    ///   hidden when excluded (`is_excluded`, type 2, the billboards) or
    ///   when its phase passes the exclusion's depth (above 0) or else the
    ///   block's density scale.
    /// - A rock put back on the sphere is shown at alpha 0 for the frame,
    ///   then hidden the same ways, and goes no further this frame.
    /// - A visible rock's alpha: beyond the sphere's centre along the view
    ///   the fade band narrows with depth (`fade_dist_percent`), before it
    ///   the band is `start[2]`; then before the near fade plane it fades
    ///   to 0 at the far one.
    ///
    /// The rocks' visibility and alpha are what [`super::billboard_draw::emit`]
    /// draws. The rand draws are [`Self::place_rocks`]'s.
    #[allow(clippy::too_many_arguments)]
    pub fn place_and_fade(
        &mut self,
        camera_pos: [f32; 3],
        orientation: &[f32; 9],
        cut: bool,
        has_shape: bool,
        zone: Option<&game_sim::data::zone::Zone>,
        exclusion: Option<&game_sim::data::zone::exclusion::AsteroidExclusionZoneMgr>,
        rand: &mut CrtRand,
    ) {
        use game_sim::data::zone::exclusion::ExcludeObjectType;
        if !has_shape || self.rocks.is_empty() {
            return;
        }
        let forward = [-orientation[2], -orientation[5], -orientation[8]];
        let far = f64::from(self.start[1]);
        let centre: [f32; 3] =
            [0, 1, 2].map(|i| (f64::from(forward[i]) * far + f64::from(camera_pos[i])) as f32);
        let radius = self.start[0];
        let radius_sq = f64::from(radius) * f64::from(radius);
        let fade_sq = f64::from(self.start[2]) * f64::from(self.start[2]);
        let inv_fade_sq = 1.0 / fade_sq;
        let inner_sq = radius_sq - fade_sq;
        let density = self.density_scale;
        let [plane_far, plane_near] = self.fade_planes;
        let fade_pct = f64::from(self.params.fade_dist_percent);
        let outside = |pos: [f32; 3]| {
            zone.is_some_and(|z| {
                z.immersion(neuron_core::math::Vector::new(pos[0], pos[1], pos[2])) as f32 == 0.0
            })
        };
        // `is_excluded` (slot 1) with a -1 depth, then the phase against
        // the depth (above 0) or the density scale: whether it hides.
        let excluded = |pos: [f32; 3], phase: f32| -> Option<bool> {
            let x = exclusion?;
            let mut depth = -1.0_f32;
            let p = neuron_core::math::Vector::new(pos[0], pos[1], pos[2]);
            if x.is_excluded(p, ExcludeObjectType::Billboard, &mut depth) {
                return Some(true);
            }
            Some(if depth > 0.0 {
                phase > depth
            } else {
                phase > density
            })
        };
        let dist_sq_of = |pos: [f32; 3]| {
            let d = [0, 1, 2].map(|i| f64::from(pos[i]) - f64::from(centre[i]));
            (d[0] * d[0] + d[2] * d[2]) + d[1] * d[1]
        };
        for rock in &mut self.rocks {
            let dist_sq;
            if cut {
                let offset = game_sim::object::csys::random_inside_sphere(radius, rand);
                rock.pos = [
                    (f64::from(centre[0]) + f64::from(offset.x)) as f32,
                    (f64::from(centre[1]) + f64::from(offset.y)) as f32,
                    (f64::from(centre[2]) + f64::from(offset.z)) as f32,
                ];
                if outside(rock.pos) {
                    rock.visible = false;
                    continue;
                }
                rock.visible = true;
                // An excluded rock, or one whose phase passes the depth or
                // the density, is hidden (and skipped below either way).
                if excluded(rock.pos, rock.phase) == Some(true) {
                    rock.visible = false;
                    continue;
                }
                dist_sq = dist_sq_of(rock.pos);
            } else {
                dist_sq = dist_sq_of(rock.pos);
                if dist_sq > radius_sq + 10.0 {
                    rock.visible = true;
                    let dir = crate::explosion::random_on_unit_sphere(rand);
                    let r = f64::from(radius);
                    let offset_z = (r * f64::from(dir.z)) as f32;
                    rock.pos = [
                        (r * f64::from(dir.x) + f64::from(centre[0])) as f32,
                        (r * f64::from(dir.y) + f64::from(centre[1])) as f32,
                        (f64::from(offset_z) + f64::from(centre[2])) as f32,
                    ];
                    rock.alpha = 0.0;
                    if outside(rock.pos) {
                        rock.visible = false;
                        continue;
                    }
                    if excluded(rock.pos, rock.phase) == Some(true) {
                        rock.visible = false;
                    }
                    continue;
                }
            }
            if !rock.visible {
                continue;
            }
            let depth_d = (f64::from(rock.pos[0] - camera_pos[0]) * f64::from(forward[0])
                + f64::from(rock.pos[2] - camera_pos[2]) * f64::from(forward[2]))
                + f64::from(rock.pos[1] - camera_pos[1]) * f64::from(forward[1]);
            let depth = depth_d as f32;
            if depth_d > far {
                let rr = f64::from(radius);
                let mut t = 1.0 - (rr - (f64::from(depth) - far)) / rr;
                if t > 1.0 {
                    t = 1.0;
                }
                let band = ((1.0 - fade_pct) * t * 0.5 + fade_pct) * rr;
                let band_sq = band * band;
                rock.alpha = if dist_sq > radius_sq - band_sq {
                    ((radius_sq - dist_sq) / band_sq) as f32
                } else {
                    1.0
                };
            } else {
                rock.alpha = if dist_sq > inner_sq {
                    ((radius_sq - dist_sq) * inv_fade_sq) as f32
                } else {
                    1.0
                };
            }
            if rock.alpha < 0.02 {
                continue;
            }
            if depth < plane_far {
                rock.alpha = if depth < plane_near {
                    0.0
                } else {
                    ((f64::from(depth) - f64::from(plane_near))
                        / (f64::from(plane_far) - f64::from(plane_near))
                        * f64::from(rock.alpha)) as f32
                };
            }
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
    /// The field's own band (`[Band]`, `+0xfc`), built about its zone.
    pub band: Option<super::band::BandRing>,
    /// Each `[ExclusionBand]` (`+0x184`), built about the last of its zones
    /// the system has; one with none found is not kept.
    pub exclusion_bands: Vec<super::band::BandRing>,
    /// The field's zone, which the exclusion bands' fraction
    /// (`near_field_fraction`) reads; `None` without exclusion bands.
    pub band_zone: Option<game_sim::data::zone::Zone>,
    /// The common field (`+0x04`, `CAsteroidField`) without its exclusion
    /// manager ([`Self::exclusion`]): the grid, rotations and `[Cube]`
    /// rocks the near-field walk reads ([`super::cube_field`]).
    pub common: game_sim::object::field::FieldRuntime,
    /// The field's zone (`+0x1c`), which the near-field walk tests the
    /// cubes against; `None` when the system has no such zone.
    pub field_zone: Option<game_sim::data::zone::Zone>,
    /// `+0x230`, `CliAsteroidApplyDetail`'s scale of the fill distance.
    pub detail_scale: f32,
    /// The `[Cube]` rocks' models, orientations and offsets, in order, for
    /// the merged cube mesh (`CliAsteroidMergeCubeMesh`); a rock whose
    /// archetype the data does not have is left out.
    pub cube_rocks: Vec<neuron_client::engine::field_mesh::FieldMeshRock>,
    /// The merged cube mesh: `None` until the first drawn frame makes it,
    /// then `Some(None)` when no rock's mesh was found.
    pub cube_mesh: Option<Option<neuron_client::engine::field_mesh::FieldMeshId>>,
    /// `+0xd4`, the nebula its ambient pass lights and fogs by, as an index
    /// into the system's: the one at the zone's centre from the first
    /// update on (`+0x21c`; the outer `None` before it). With
    /// `contains_fog_zone` the pass takes the camera's field controller
    /// instead.
    pub nebula: Option<Option<usize>>,
    /// `+0x08`, the records of the common field's rocks, by cube.
    pub rocks: super::field_rocks::FieldRocks,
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
        let mut billboards = file.billboards.clone().map(|b| {
            let mut block = BillboardBlock::new(b, detail);
            // `BillboardApplyTints` with the field's tints as read
            // before the section (the `[Field]` section comes first).
            block.apply_tints(file.field.diffuse, file.field.ambient);
            block
        });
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
            (common.fill_dist, common.empty_freq) = common_fill(&file, scale);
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
        // The `[Cube]` rocks for the merged mesh: each archetype's
        // `DA_archetype` and `material_library` files.
        let strings = cx.world.strings();
        let cube_rocks = common
            .arch_list
            .iter()
            .filter_map(|rock| {
                let root = &data.archetypes.asteroids.get(&rock.arch)?.root;
                let materials = root
                    .material_paths
                    .iter()
                    .map(|(path, _)| strings.get(*path).to_vec())
                    .filter(|p| !p.is_empty())
                    .collect();
                Some(neuron_client::engine::field_mesh::FieldMeshRock {
                    path: strings.get(root.da_archetype).to_vec(),
                    materials,
                    orient: rock.orient,
                    offset: rock.extent,
                })
            })
            .collect();
        // `CliAsteroidApplyDetail`'s setters: the client asteroids' and
        // the dynamic asteroids' (100) exclusion distances.
        let mut exclusion = common.exclusion.take();
        if let Some(mgr) = exclusion.as_mut() {
            // `SetMaxCliDist`, inlined: `fill_dist * scale * 1.25f`,
            // squared on the FPU and stored as a float.
            let cli = f64::from(file.field.fill_dist) * f64::from(scale) * f64::from(1.25_f32);
            mgr.set_max_cliasteroid_exclusion_distance_sq((cli * cli) as f32);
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
        // The field's own band gets the zone and its rings.
        let band = file.band.as_ref().and_then(|b| {
            let zone = cx.universe.zones.get(&zone)?;
            Some(super::band::BandRing::build(
                b,
                file.field.diffuse,
                file.field.ambient,
                file.field.ambient_increase,
                zone,
            ))
        });
        // Each exclusion band gets the field's tints and ambient increase
        // and its rings about the last of its zones the system has
        // (`Universe::get_zone`).
        let exclusion_bands: Vec<_> = file
            .exclusion_bands
            .iter()
            .filter_map(|b| {
                let ex_zone = b
                    .zones
                    .iter()
                    .rev()
                    .find_map(|name| cx.universe.zones.get(&create_id(name)))?;
                Some(super::band::BandRing::build(
                    b,
                    file.field.diffuse,
                    file.field.ambient,
                    file.field.ambient_increase,
                    ex_zone,
                ))
            })
            .collect();
        let band_zone = (!exclusion_bands.is_empty())
            .then(|| cx.universe.zones.get(&zone).cloned())
            .flatten();
        Some(ClientAsteroidField {
            band,
            exclusion_bands,
            band_zone,
            path: path.to_vec(),
            zone,
            file,
            billboards,
            exclusion,
            exclusion_timer: 100.0,
            dynamic,
            common: game_sim::object::field::FieldRuntime::new(common),
            field_zone: cx.universe.zones.get(&zone).cloned(),
            detail_scale: scale,
            cube_rocks,
            cube_mesh: None,
            nebula: None,
            rocks: Default::default(),
        })
    }
}

/// What a field sets on its common field: `set_fill_dist(ftol(fill *
/// Scale230))` at the load and each `CliAsteroidApplyDetail`, and
/// `set_empty_freq` at the load.
pub(super) fn common_fill(
    file: &super::asteroid_field::AsteroidFieldFile,
    scale: f32,
) -> (i32, f32) {
    let fill = neuron_core::num::trunc_to_i32(f64::from(file.field.fill_dist) * f64::from(scale));
    (fill, file.field.empty_cube_frequency)
}

impl ClientAsteroidField {
    /// `CliAsteroidApplyDetail(detail)`, when the `Asteroids` option is
    /// applied after the load (`CliAsteroidApplyGlobalDetail`): the fill's
    /// scale, then, for a field whose file opened, the billboards' fade
    /// planes and quality, their rocks rebuilt from `rand`
    /// (`BillboardSetQuality`'s `BillboardEnsureRocks`), the client
    /// asteroids' exclusion cut-off (`SetMaxCliDist`) and each dynamic
    /// manager's slots at the new detail. The field's own common field
    /// takes its fill here (PT241), the shared world's in the space frame
    /// ([`super::entry::EntryFields::common_fills`]).
    pub fn apply_detail(&mut self, detail: f32, mut world: Option<&mut World>, rand: &mut CrtRand) {
        let d = f64::from(detail);
        let scale = ((1.0 - d) * f64::from(0.65_f32) + d) as f32;
        self.detail_scale = scale;
        if !self.file.opened {
            return;
        }
        self.common.field.fill_dist = common_fill(&self.file, scale).0;
        let fill_dist = f64::from(self.file.field.fill_dist);
        if let Some(block) = self.billboards.as_mut() {
            let fill = (fill_dist * f64::from(scale)) as f32;
            let far = (f64::from(self.file.field.cube_size) * f64::from(1.25_f32) + f64::from(fill))
                as f32;
            block.set_fade_planes(fill, far);
            block.quality = quality(detail);
            block.ensure_rocks(rand);
        }
        if let Some(mgr) = self.exclusion.as_mut() {
            let cli = fill_dist * f64::from(scale) * f64::from(1.25_f32);
            mgr.set_max_cliasteroid_exclusion_distance_sq((cli * cli) as f32);
        }
        for manager in &mut self.dynamic {
            manager.apply_detail(detail, world.as_deref_mut());
        }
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

    /// `BillboardDraw`'s opaque-pass loop (D1724, PT42): a cut scatters
    /// every rock inside the sphere; one beyond the near fade plane and
    /// inside the inner band is opaque, one in the band at the sphere's
    /// edge fades; the emit draws the opaque rocks first, then the faded
    /// ones above 0.02 blended; a rock put back on the sphere next frame is
    /// at alpha 0 and drawn by neither.
    #[test]
    fn the_rocks_fade_at_the_sphere_edge_and_draw_in_two_passes() {
        use super::super::billboard_draw::{emit, face_camera, unlit_colors};
        let mut b = block(200, [10.0, 20.0]);
        let mut rand = CrtRand::with_seed(11);
        b.ensure_rocks(&mut rand);
        let ident = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        b.right = face_camera(&mut b.up, [0.0, 0.0, -1.0]);
        b.place_and_fade([0.0; 3], &ident, true, true, None, None, &mut rand);
        assert!(b.rocks.iter().all(|r| r.visible), "no zone, no exclusion");
        let opaque = b
            .rocks
            .iter()
            .filter(|r| r.alpha.partial_cmp(&1.0) != Some(std::cmp::Ordering::Less))
            .count();
        let faded = b
            .rocks
            .iter()
            .filter(|r| r.alpha < 1.0 && r.alpha > 0.02)
            .count();
        assert!(opaque > 0 && faded > 0, "{opaque} opaque, {faded} faded");
        let list = emit(&b, b.right, &unlit_colors(&b));
        assert_eq!(list.opaque.len(), opaque);
        assert_eq!(list.blended.len(), faded);
        // A rock moved past the sphere comes back on it at alpha 0.
        b.rocks[0].pos = [1.0e6, 0.0, 0.0];
        b.place_and_fade([0.0; 3], &ident, false, true, None, None, &mut rand);
        assert_eq!(b.rocks[0].alpha, 0.0);
        assert!(b.rocks[0].visible);
        let list = emit(&b, b.right, &unlit_colors(&b));
        let drawn = |list: &super::super::billboard_draw::BillboardDrawList| {
            list.opaque.len() + list.blended.len()
        };
        assert!(drawn(&list) < b.rocks.len());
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

    /// The draws `f` makes on this thread.
    fn draws(f: impl FnOnce()) -> usize {
        neuron_core::rng::log_draws(true);
        let _ = neuron_core::rng::take_draws();
        f();
        let n = neuron_core::rng::take_draws().len();
        neuron_core::rng::log_draws(false);
        n
    }

    /// `BillboardDraw`'s placement (PT75): a cut scatters every rock inside
    /// the sphere about the point `start[1]` along the view (three draws
    /// each); a still camera draws nothing; a camera that moved off puts
    /// every rock left outside back on the sphere (two draws each).
    #[test]
    fn the_rocks_are_scattered_on_a_cut_and_respawned_out_of_range() {
        let mut b = block(8, [100.0, 300.0]);
        let mut rand = CrtRand::with_seed(7);
        b.ensure_rocks(&mut rand);
        assert_eq!(b.rocks.len(), 8);
        let [radius, far, _] = b.start;
        // Looking down -Z: the view axis is the third column negated.
        let ident = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let centre = [0.0, 0.0, -far];
        let n = draws(|| b.place_rocks([0.0; 3], &ident, true, true, &mut rand));
        assert_eq!(n, 24);
        for rock in &b.rocks {
            let d = (0..3)
                .map(|i| f64::from(rock.pos[i] - centre[i]).powi(2))
                .sum::<f64>()
                .sqrt();
            assert!(d <= f64::from(radius) + 1e-2, "inside the sphere: {d}");
        }
        let n = draws(|| b.place_rocks([0.0; 3], &ident, false, true, &mut rand));
        assert_eq!(n, 0, "every rock in range");
        let away = [0.0, 0.0, 10.0 * far];
        let n = draws(|| b.place_rocks(away, &ident, false, true, &mut rand));
        assert_eq!(n, 16);
        let centre = [0.0, 0.0, 10.0 * far - far];
        for rock in &b.rocks {
            let d = (0..3)
                .map(|i| f64::from(rock.pos[i] - centre[i]).powi(2))
                .sum::<f64>()
                .sqrt();
            assert!((d - f64::from(radius)).abs() < 1.0, "on the sphere: {d}");
        }
        // No shape: nothing placed.
        let n = draws(|| b.place_rocks([0.0; 3], &ident, true, false, &mut rand));
        assert_eq!(n, 0);
    }

    /// `BillboardNearCamera`: true without a zone; within the zone's radius
    /// plus 1.25 of the start distances, and that close to its surface.
    #[test]
    fn the_billboards_are_drawn_near_their_zone() {
        let b = block(4, [100.0, 300.0]);
        assert!(b.near_camera(None, [1.0e6, 0.0, 0.0]));
        let mut zone = game_sim::data::zone::Zone::new(1);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = neuron_core::math::Vector::new(1000.0, 1000.0, 1000.0);
        let margin = (b.start[1] + b.start[0]) * 1.25;
        assert!(b.near_camera(Some(&zone), [1000.0 + margin - 1.0, 0.0, 0.0]));
        assert!(!b.near_camera(Some(&zone), [1000.0 + margin + 10.0, 0.0, 0.0]));
    }
}
