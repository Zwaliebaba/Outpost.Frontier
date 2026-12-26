//! The space camera's scene in the engine (P5.4c, first part): the
//! system's star sphere (`FStarSphereBackground`, `star_sys.cpp`) and the
//! client objects' models (`space_scene_obj_draw.cpp`'s object pass), kept
//! as the engine's models from frame to frame.
//!
//! The reference enqueues each object it draws in the camera's
//! `DrawScene` and renders its engine instance with its LOD, lights and
//! fog. Here each ship and solar the client knows gets a model of its
//! archetype's `DA_archetype` file the first frame it is seen, posed from
//! the object's position and orientation every frame, hidden while the
//! reference would not draw it and destroyed when the object goes. The
//! LOD, the lights, the fog and the other object kinds are later parts of
//! P5.4c (D1418).

use std::collections::BTreeMap;

use neuron_client::engine::LodBind;
use neuron_client::engine::light::ModelLighting;
use neuron_client::render::mesh::manager::{DRAW_KEEP_CURRENT, DRAW_PICK_SWITCH};
use neuron_core::graph::GraphLibrary;
use neuron_core::math::{Transform, Vector, transform_xform};

use crate::objects::{
    ClientObjectKind, ClientObjects, GameobjKey, ObjectView, SPATIAL_UPDATE_RADIUS,
};
use crate::scene_lights::{LightingOptions, SceneLights};
use crate::star_system::{Background, StarSystemFile};

/// `kGameOptBackgroundGroup`, "[BACKGROUND]".
pub const OPT_BACKGROUND: u32 = 0x19;
/// `kGameOptStars`, "STARS".
pub const OPT_STARS: u32 = 0x1a;
/// `kGameOptObjectsGroup`, "[OBJECTS]".
pub const OPT_OBJECTS: u32 = 0x1b;
/// `kGameOptShips`, "SHIPS".
pub const OPT_SHIPS: u32 = 0x1d;
/// `kGameOptProjectiles`, "PROJECTILES".
pub const OPT_PROJECTILES: u32 = 0x1e;
/// `kGameOptDebris`, "DEBRIS".
pub const OPT_DEBRIS: u32 = 0x1f;
/// `kGameOptSolar`, "SOLAR".
pub const OPT_SOLAR: u32 = 0x20;
/// `kGameOptPlanets`, "PLANETS".
pub const OPT_PLANETS: u32 = 0x23;
/// `SUN` (game option 0x24): a solar with a star draws it.
pub const OPT_SUN: u32 = 0x24;

/// `kDefaultZFar`: the far solars' pass's far plane.
const FAR_PASS_Z: f32 = 250_000.0;

/// `FStarSphereBackground::DesiredQuality` as constructed.
const DEFAULT_QUALITY: i32 = 3;

/// The engine calls the scene makes; the client's engine answers them.
pub trait SceneModels {
    /// `ClientMeshHolderLoad`: a model of a file of the data, at the
    /// origin; `None` when the file does not load.
    fn create_model(&mut self, path: &[u8]) -> Option<usize>;
    /// [`SceneModels::create_model`] with the archetype's extra material
    /// files loaded first (`MiscUtilLoadEngineInstance`'s
    /// `material_paths`), held as long as the model.
    fn create_model_with_materials(&mut self, path: &[u8], materials: &[Vec<u8>]) -> Option<usize> {
        let _ = materials;
        self.create_model(path)
    }
    /// `CliAsteroidMergeCubeMesh`: an asteroid field's merged cube mesh
    /// from its `[Cube]` rocks at `lod` (D1724); `None` without one.
    fn create_field_mesh(
        &mut self,
        rocks: &[neuron_client::engine::field_mesh::FieldMeshRock],
        lod: i32,
    ) -> Option<neuron_client::engine::field_mesh::FieldMeshId> {
        let _ = (rocks, lod);
        None
    }
    /// Releases a field mesh ([`SceneModels::create_field_mesh`]).
    fn destroy_field_mesh(&mut self, mesh: neuron_client::engine::field_mesh::FieldMeshId) {
        let _ = mesh;
    }
    /// `GetInstanceExtent(root, 0)`: the radius and centre of the sphere
    /// around the model.
    fn model_extent(&mut self, model: usize) -> (f32, Vector);
    /// `SetInstanceMatrix` and `UpdateInstance` on the model's root.
    fn place_model(&mut self, model: usize, transform: &Transform);
    /// Whether the frame draws the model.
    fn set_model_visible(&mut self, model: usize, visible: bool);
    /// `ClientMeshHolderRelease`.
    fn destroy_model(&mut self, model: usize);
    /// `EquippedObjSubmitDraw`'s cloak: `Some(opacity)` stored as the
    /// model's instance value, with `cloak_material` the cloak override
    /// material for its draw; `None` removes both.
    fn set_model_cloak(&mut self, model: usize, opacity: Option<f32>, cloak_material: bool) {
        let _ = (model, opacity, cloak_material);
    }
    /// `GameobjSubmitDraw`'s environment map: `Some(name)` stored as the
    /// model's instance value with the environment-map override material
    /// for its draw (unless the cloak's override holds it); `None` draws
    /// it without.
    fn set_model_envmap(&mut self, model: usize, name: Option<&[u8]>) {
        let _ = (model, name);
    }
    /// `GameobjSubmitDraw`'s `RenderInstance` flags for the model, after
    /// `BindRendererLods(root, level, nullptr)` when `bind` holds a level.
    fn set_model_draw(&mut self, model: usize, flags: u32, bind: Option<LodBind>) {
        let _ = (model, flags, bind);
    }
    /// The waypoint marker's draw in place of the model's own
    /// ([`neuron_client::engine::Engine::set_model_marker`]).
    fn set_model_marker(
        &mut self,
        model: usize,
        marker: Option<neuron_client::engine::ModelMarker>,
    ) {
        let _ = (model, marker);
    }
    /// `SetInstanceUserData`: the five floats the model's materials read.
    fn set_model_user_floats(&mut self, model: usize, floats: [f32; 5]) {
        let _ = (model, floats);
    }
    /// `DetachInstance`: the part of `model` named by the CRC `part` leaves
    /// it as a model of its own (a debris piece); `None` without the part.
    fn detach_part(&mut self, model: usize, part: u32) -> Option<usize> {
        let _ = (model, part);
        None
    }
    /// `FindHardpoint_PS(model's root, name)`: the hardpoint in the root's
    /// space, `None` without it.
    fn model_hardpoint(&mut self, model: usize, name: &[u8]) -> Option<Transform> {
        let _ = (model, name);
        None
    }
    /// The part cache's records of the model
    /// ([`neuron_client::engine::Engine::model_wire_parts`]).
    fn model_wire_parts(&mut self, model: usize) -> Vec<neuron_client::engine::WirePart> {
        let _ = model;
        Vec::new()
    }
    /// The star sphere's layers, in draw order (`DrawStarsphere` each).
    fn set_starspheres(&mut self, models: &[usize]);
    /// The model's pass and sort key (`DrawScene`'s buckets).
    fn set_model_pass(
        &mut self,
        model: usize,
        pass: Option<(neuron_client::engine::ModelPass, f32)>,
    ) {
        let _ = (model, pass);
    }
    /// The passes' far planes.
    fn set_scene_planes(&mut self, planes: Option<neuron_client::engine::ScenePlanes>) {
        let _ = planes;
    }
    /// The model's mesh parts: name, render archetype and level count.
    fn model_lod_parts(&mut self, model: usize) -> Vec<(Vec<u8>, i32, i32)> {
        let _ = model;
        Vec::new()
    }
    /// `SetArchetypeLodRange` and `SetArchetypeRootLodSelection` on a part.
    fn set_archetype_lod_range(
        &mut self,
        handle: i32,
        level: i32,
        near: f32,
        far: f32,
        flags: u32,
    ) {
        let _ = (handle, level, near, far, flags);
    }
    /// `SolarSpheresApplyDetail` on a planet's sphere
    /// ([`neuron_client::engine::Engine::set_model_sphere_detail`]).
    fn set_model_sphere_detail(&mut self, model: usize, max_level: i32, lod_scale: f32) {
        let _ = (model, max_level, lod_scale);
    }
    /// The lights the model is drawn with (`StarSysApplyObjectLighting`'s
    /// result for its object).
    fn set_model_lighting(&mut self, model: usize, lighting: Option<ModelLighting>);
    /// [`neuron_client::engine::Engine::set_model_joint_params`]: the
    /// joint parameters of the instances below the model's root, in the
    /// tree's depth-first order. Nothing by default.
    fn set_model_joint_params(&mut self, _model: usize, _params: &[Vec<f32>]) {}
    /// [`neuron_client::engine::Engine::set_model_part_joints`]: the joint
    /// parameters of the model's parts, by their name CRCs. Nothing by
    /// default.
    fn set_model_part_joints(&mut self, _model: usize, _parts: &[(u32, Vec<f32>)]) {}
    /// `LoadSolarStarArchIni`: the star sphere's shapes from `path`.
    fn load_star_shapes(&mut self, _path: &[u8]) -> bool {
        false
    }
    /// A shape of the star sphere's shapes (`G_StarSphereShapeDB.Find`).
    fn star_shape(&mut self, _name: &[u8]) -> Option<neuron_client::engine::StarShape> {
        None
    }
    /// A nebula file's `[TexturePanels]` shapes (`NebulaShapes`).
    fn load_nebula_shapes(&mut self, _path: &[u8]) -> bool {
        false
    }
    /// A shape of the nebulae's shapes.
    fn nebula_shape(&mut self, _name: &[u8]) -> Option<neuron_client::engine::StarShape> {
        None
    }
}

impl<B: neuron_client::render::ff::device::Backend + 'static> SceneModels
    for neuron_client::engine::Engine<B>
{
    fn create_model(&mut self, path: &[u8]) -> Option<usize> {
        neuron_client::engine::Engine::create_model(self, path)
            .ok()
            .map(neuron_client::engine::ModelId::index)
    }
    fn create_model_with_materials(&mut self, path: &[u8], materials: &[Vec<u8>]) -> Option<usize> {
        neuron_client::engine::Engine::create_model_with_materials(self, path, materials)
            .ok()
            .map(neuron_client::engine::ModelId::index)
    }
    fn create_field_mesh(
        &mut self,
        rocks: &[neuron_client::engine::field_mesh::FieldMeshRock],
        lod: i32,
    ) -> Option<neuron_client::engine::field_mesh::FieldMeshId> {
        neuron_client::engine::Engine::create_field_mesh(self, rocks, lod)
    }
    fn destroy_field_mesh(&mut self, mesh: neuron_client::engine::field_mesh::FieldMeshId) {
        neuron_client::engine::Engine::destroy_field_mesh(self, mesh);
    }
    fn set_model_user_floats(&mut self, model: usize, floats: [f32; 5]) {
        let model = neuron_client::engine::ModelId::from_index(model);
        neuron_client::engine::Engine::set_model_user_floats(self, model, floats);
    }
    fn model_extent(&mut self, model: usize) -> (f32, Vector) {
        neuron_client::engine::Engine::model_extent(
            self,
            neuron_client::engine::ModelId::from_index(model),
        )
    }
    fn place_model(&mut self, model: usize, transform: &Transform) {
        self.set_model_transform(neuron_client::engine::ModelId::from_index(model), transform);
    }
    fn model_wire_parts(&mut self, model: usize) -> Vec<neuron_client::engine::WirePart> {
        neuron_client::engine::Engine::model_wire_parts(
            self,
            neuron_client::engine::ModelId::from_index(model),
        )
    }
    fn set_model_visible(&mut self, model: usize, visible: bool) {
        neuron_client::engine::Engine::set_model_visible(
            self,
            neuron_client::engine::ModelId::from_index(model),
            visible,
        );
    }
    fn destroy_model(&mut self, model: usize) {
        neuron_client::engine::Engine::destroy_model(
            self,
            neuron_client::engine::ModelId::from_index(model),
        );
    }
    fn set_model_cloak(&mut self, model: usize, opacity: Option<f32>, cloak_material: bool) {
        neuron_client::engine::Engine::set_model_cloak(
            self,
            neuron_client::engine::ModelId::from_index(model),
            opacity,
            cloak_material,
        );
    }
    fn set_model_envmap(&mut self, model: usize, name: Option<&[u8]>) {
        neuron_client::engine::Engine::set_model_envmap(
            self,
            neuron_client::engine::ModelId::from_index(model),
            name,
        );
    }
    fn set_model_draw(&mut self, model: usize, flags: u32, bind: Option<LodBind>) {
        let id = neuron_client::engine::ModelId::from_index(model);
        neuron_client::engine::Engine::set_model_draw(self, id, flags, bind);
    }
    fn set_model_marker(
        &mut self,
        model: usize,
        marker: Option<neuron_client::engine::ModelMarker>,
    ) {
        let id = neuron_client::engine::ModelId::from_index(model);
        neuron_client::engine::Engine::set_model_marker(self, id, marker);
    }
    fn detach_part(&mut self, model: usize, part: u32) -> Option<usize> {
        self.detach_model_part(neuron_client::engine::ModelId::from_index(model), part)
            .map(neuron_client::engine::ModelId::index)
    }
    fn model_hardpoint(&mut self, model: usize, name: &[u8]) -> Option<Transform> {
        self.model_hardpoint_ps(neuron_client::engine::ModelId::from_index(model), name)
    }
    fn set_starspheres(&mut self, models: &[usize]) {
        let ids: Vec<_> = models
            .iter()
            .map(|&m| neuron_client::engine::ModelId::from_index(m))
            .collect();
        neuron_client::engine::Engine::set_starspheres(self, &ids);
    }
    fn set_model_pass(
        &mut self,
        model: usize,
        pass: Option<(neuron_client::engine::ModelPass, f32)>,
    ) {
        neuron_client::engine::Engine::set_model_pass(
            self,
            neuron_client::engine::ModelId::from_index(model),
            pass,
        );
    }
    fn set_scene_planes(&mut self, planes: Option<neuron_client::engine::ScenePlanes>) {
        neuron_client::engine::Engine::set_scene_planes(self, planes);
    }
    fn model_lod_parts(&mut self, model: usize) -> Vec<(Vec<u8>, i32, i32)> {
        neuron_client::engine::Engine::model_lod_parts(
            self,
            neuron_client::engine::ModelId::from_index(model),
        )
    }
    fn set_archetype_lod_range(
        &mut self,
        handle: i32,
        level: i32,
        near: f32,
        far: f32,
        flags: u32,
    ) {
        neuron_client::engine::Engine::set_archetype_lod_range(
            self, handle, level, near, far, flags,
        );
    }
    fn set_model_sphere_detail(&mut self, model: usize, max_level: i32, lod_scale: f32) {
        let id = neuron_client::engine::ModelId::from_index(model);
        neuron_client::engine::Engine::set_model_sphere_detail(self, id, max_level, lod_scale);
    }
    fn set_model_lighting(&mut self, model: usize, lighting: Option<ModelLighting>) {
        neuron_client::engine::Engine::set_model_lighting(
            self,
            neuron_client::engine::ModelId::from_index(model),
            lighting,
        );
    }
    fn set_model_part_joints(&mut self, model: usize, parts: &[(u32, Vec<f32>)]) {
        neuron_client::engine::Engine::set_model_part_joints(
            self,
            neuron_client::engine::ModelId::from_index(model),
            parts,
        );
    }
    fn set_model_joint_params(&mut self, model: usize, params: &[Vec<f32>]) {
        neuron_client::engine::Engine::set_model_joint_params(
            self,
            neuron_client::engine::ModelId::from_index(model),
            params,
        );
    }
    fn load_star_shapes(&mut self, path: &[u8]) -> bool {
        neuron_client::engine::Engine::load_star_shapes(self, path)
    }
    fn star_shape(&mut self, name: &[u8]) -> Option<neuron_client::engine::StarShape> {
        neuron_client::engine::Engine::star_shape(self, name)
    }
    fn load_nebula_shapes(&mut self, path: &[u8]) -> bool {
        neuron_client::engine::Engine::load_nebula_shapes(self, path)
    }
    fn nebula_shape(&mut self, name: &[u8]) -> Option<neuron_client::engine::StarShape> {
        neuron_client::engine::Engine::nebula_shape(self, name)
    }
}

/// The game options the scene reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneOptions {
    /// "[BACKGROUND]".
    pub background: bool,
    /// "STARS".
    pub stars: bool,
    /// "[OBJECTS]".
    pub objects: bool,
    /// "SHIPS".
    pub ships: bool,
    /// "PROJECTILES".
    pub projectiles: bool,
    /// "DEBRIS".
    pub debris: bool,
    /// "SOLAR".
    pub solar: bool,
    /// "PLANETS".
    pub planets: bool,
    /// [`OPT_SUN`].
    pub sun: bool,
}

impl SceneOptions {
    /// The options as `GetGameOption` answers them.
    pub fn read(option: impl Fn(u32) -> i32) -> Self {
        Self {
            background: option(OPT_BACKGROUND) != 0,
            stars: option(OPT_STARS) != 0,
            objects: option(OPT_OBJECTS) != 0,
            ships: option(OPT_SHIPS) != 0,
            projectiles: option(OPT_PROJECTILES) != 0,
            debris: option(OPT_DEBRIS) != 0,
            solar: option(OPT_SOLAR) != 0,
            planets: option(OPT_PLANETS) != 0,
            sun: option(OPT_SUN) != 0,
        }
    }
}

/// What one frame's scene reads.
pub struct SceneFrame<'a> {
    /// The options.
    pub options: SceneOptions,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// Where their poses and model files are read.
    pub view: &'a dyn ObjectView,
    /// The player's ship (`GetPlayerObjRW`).
    pub player: Option<GameobjKey>,
    /// The cockpit camera is the active one (`IsFirstPersonCameraCurrent`).
    pub first_person: bool,
    /// The active camera's position; `None` without an active camera
    /// (the scene is not drawn).
    pub camera: Option<Vector>,
    /// The `LIGHTING` and `AMBIENT` options.
    pub lighting: LightingOptions,
    /// The client's elapsed time (the lights' colour curves).
    pub now: f32,
    /// `G_SpaceDrawRange`: the system's draw range; past it only solars are
    /// enqueued.
    pub draw_range: f32,
    /// The frame's nebulae and field controller (`SelectFieldControllers`);
    /// `None` without nebulae.
    pub fields: Option<&'a crate::space_effects::FieldFrame>,
    /// The debris pieces split off objects: the piece, the object it left
    /// and its part's name CRC ([`crate::debris::DebrisObject::split`]).
    pub pieces: &'a [(GameobjKey, game_sim::object::ObjHandle, u32)],
    /// The ships' companions' `pilot_mesh` (`FCliShip` +0x64), the
    /// `[Simple]` archetype by the ship archetype
    /// ([`crate::cli_arch::CliArchDb::ship_pilot`]).
    pub pilots: Option<&'a crate::cli_arch::CliArchDb>,
    /// `SpaceObjDrawPass`'s jump arm: the player's jump is in the tunnel
    /// (states 2 and 3), so the scene is not drawn but the player's ship
    /// (with the tunnel and the effects, drawn elsewhere).
    pub jump_tunnel: bool,
    /// What lights the player's ship there; read with `jump_tunnel` only.
    pub tunnel_lighting: crate::scene_lights::TunnelLighting,
    /// The active camera's view transform and frustum, for the LOD pick's
    /// `ClassifySphere` (`GameobjPickLod`); `None` without an active
    /// camera.
    pub frustum: Option<(Transform, &'a neuron_client::ui::camera::Camera)>,
}

/// One star sphere layer (`FStarSphereLayer`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Layer {
    /// `Name`: the model's file.
    name: Vec<u8>,
    /// `Holder`: the loaded model.
    model: Option<usize>,
}

/// One object's model.
#[derive(Clone, Debug, PartialEq)]
struct ObjectModel {
    /// The world object it draws, by which a piece split off it finds it
    /// after the owner's client object is gone.
    handle: Option<game_sim::object::ObjHandle>,
    /// The engine's model; `None` when the file did not load (not tried
    /// again).
    model: Option<usize>,
    /// The model's extent radius (`GetInstanceExtent(root, 0)`).
    extent: f32,
    /// The companion's `LodPick`: beyond it the object is not drawn (-1
    /// for none).
    lod_pick: f32,
    /// Its model is a part taken from another object's.
    piece: bool,
    /// Drawn this frame.
    visible: bool,
    /// Its effect list swept this frame (`GameobjSubmitDraw` with a LOD
    /// whose low word is 3 or above and whose high word is 0): its running
    /// lights tick and draw.
    swept: bool,
    /// `FClientEquippedObj` +0xe0 with the value: the opacity's bits the
    /// cloak stored as the root's instance value.
    cloaked: Option<u32>,
    /// The archetype companion's `envmap_material` and `distance_render`
    /// (`None` without a name).
    envmap: Option<(Vec<u8>, f32)>,
    /// The models of its mounted items (D1418, PT5).
    equipment: Vec<EquipmentDraw>,
    /// A ship's pilot mesh (`FClientShipGameobj` +0x108 and +0x118).
    pilot: Option<PilotDraw>,
    /// How many of its parts that went in place are out of the model
    /// ([`ObjectView::vanished_parts`]).
    vanished: usize,
    /// It has parts that move on joints ([`ObjectView::moving_parts`]).
    moving: bool,
}

/// A ship's pilot (`FClientShipGameobj::AttachPilotMesh`): the model of
/// the ship companion's `pilot_mesh` and its frame in the ship's space,
/// the ship's `HpPilot` with `HpConnect`'s position taken off.
#[derive(Clone, Debug, PartialEq)]
struct PilotDraw {
    /// Its `[Simple]` archetype.
    archetype: u32,
    /// The engine's model.
    model: usize,
    /// `+0x118`.
    local: Transform,
    /// Shown.
    visible: bool,
}

/// `AttachPilotMesh(companion's pilot_mesh)` at a ship's first frame: no
/// pilot without a name, without the ship's `HpPilot`, without the
/// `[Simple]` archetype or when its model does not load; the frame is
/// `HpPilot`'s orientation with `HpPilot`'s position less the mesh's
/// `HpConnect`'s (zero when it has none), and the model takes its
/// archetype's LOD ranges.
fn make_pilot(
    models: &mut dyn SceneModels,
    frame: &SceneFrame<'_>,
    object: &crate::objects::ClientObject,
    lods: &crate::arch_lod::ArchLodDb,
    lod_globals: (bool, f32),
) -> Option<PilotDraw> {
    let simple = frame.pilots?.ship_pilot(object.archetype)?;
    let pilot = frame.view.hardpoint_ps(object, b"HpPilot")?;
    let (file, materials) = frame.view.simple_model(simple)?;
    if file.is_empty() {
        return None;
    }
    let model = models.create_model_with_materials(&file, &materials)?;
    let connect = models
        .model_hardpoint(model, b"HpConnect")
        .map_or(Vector::ZERO, |c| c.translation);
    let local = Transform::new(
        pilot.rotation,
        Vector::new(
            pilot.translation.x - connect.x,
            pilot.translation.y - connect.y,
            pilot.translation.z - connect.z,
        ),
    );
    recompute_lod_pick(models, model, lods.archetypes.get(&simple), lod_globals, 1);
    models.set_model_visible(model, false);
    Some(PilotDraw {
        archetype: simple,
        model,
        local,
        visible: false,
    })
}

/// `RecomputeLodPick`: the companion's ranges onto the parts of a model of
/// its archetype, with the root selection's `flags`; the largest is the
/// companion's `LodPick`, -1 without ranges.
fn recompute_lod_pick(
    models: &mut dyn SceneModels,
    model: usize,
    lod: Option<&crate::arch_lod::CliObjLod>,
    lod_globals: (bool, f32),
    flags: u32,
) -> f32 {
    let mut pick = -1.0;
    let Some(lod) = lod.filter(|lod| !lod.nodes.is_empty()) else {
        return pick;
    };
    let context = lod.context(lod_globals);
    for (part, handle, count) in models.model_lod_parts(model) {
        if let Some(applied) = lod.apply_part(&part, count, context, &mut pick) {
            for (level, near, far) in applied.ranges {
                models.set_archetype_lod_range(handle, level, near, far, flags);
            }
        }
    }
    pick
}

/// One mounted item's model: the reference's child instance of its
/// owner's tree (`CAttachedEquip::Connect`), drawn with the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EquipmentDraw {
    /// The item's sub-object id.
    id: u16,
    /// Its archetype.
    archetype: u32,
    /// Its root instance in the shared world's scene.
    instance: neuron_core::scene::InstanceId,
    /// The engine's model; `None` when the file did not load.
    model: Option<usize>,
    /// Shown.
    visible: bool,
}

/// `GameobjPickLod`'s high word for a sphere in the view (low word 3 or
/// more), from `d`, the squared view distance of its centre
/// ([`view_distance_sq`]): 0 below the companion's `distance_render`
/// squared when that is above 0, which ends the pick; otherwise 1 when
/// `distance_render` is above 0, and 2 above the `LodPick` squared when
/// that is above 0. A high word of 2 is neither enqueued nor drawn.
fn lod_high_word(d: f64, distance_render: f32, lod_pick: f32) -> u16 {
    let mut high = 0;
    if distance_render > 0.0 {
        if d < f64::from(distance_render) * f64::from(distance_render) {
            return 0;
        }
        high = 1;
    }
    if lod_pick > 0.0 && d > f64::from(lod_pick) * f64::from(lod_pick) {
        2
    } else {
        high
    }
}

/// `GameobjPickLod`'s distance: `y*y + z*z + x*x` of the sphere's centre
/// through the view, stored as a float.
fn view_distance_sq(centre: Vector) -> f64 {
    f64::from(narrow_f32(
        f64::from(centre.y) * f64::from(centre.y)
            + f64::from(centre.z) * f64::from(centre.z)
            + f64::from(centre.x) * f64::from(centre.x),
    ))
}

/// `FClientDebrisGameobj::Slot17c`'s test of `GameobjPickLod`'s answer
/// for a piece: `centre` is `Slot178`'s centre through the view, and the
/// flag is cleared when `ClassifySphere` is below 3 (low word) or the
/// high word is 2 ([`lod_high_word`]).
fn debris_pick_clears_flag(
    camera: &neuron_client::ui::camera::Camera,
    centre: Vector,
    radius: f32,
    distance_render: f32,
    lod_pick: f32,
) -> bool {
    camera.classify_sphere([centre.x, centre.y, centre.z], radius) < 3
        || lod_high_word(view_distance_sq(centre), distance_render, lod_pick) == 2
}

/// `SpaceObjDrawPass`'s far plane for the walk: `G_SpaceDrawFar` (the
/// draw range plus 1000, `SpaceSetFarClip`), or with the camera fully
/// inside a field (`G_FieldEnclosure == 2`) the controller's
/// `FogFarClamp` when that is smaller. The near pass draws with it too
/// (`G_DrawCtxZFar`).
fn pass_far_plane(frame: &SceneFrame<'_>) -> f32 {
    let far = frame.draw_range + 1000.0;
    let Some(fields) = frame.fields else {
        return far;
    };
    if fields.fields.enclosure != 2 {
        return far;
    }
    let Some(nebula) = fields.fields.controller.and_then(|i| fields.nebulae.get(i)) else {
        return far;
    };
    let clamp = nebula.fog_far_clamp();
    let clamp = if clamp > far { far } else { clamp };
    // The volumetric nebula's thinner haze shows farther.
    match fields.replaced.far_plane {
        Some(wanted) => wanted.min(far).max(clamp),
        None => clamp,
    }
}

/// The port-only `piecemodel` record (PT48): a piece split off an object
/// as its entry is made, and how it found its model and LOD pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PieceNote {
    /// The piece's registration ([`GameobjKey::watch`]).
    pub key: u32,
    /// The owner's world object (`ObjHandle::to_key`).
    pub owner: u64,
    /// The owner's part name CRC.
    pub part: u32,
    /// The owner is still among the client's objects.
    pub owner_registered: bool,
    /// The owner's scene entry was found.
    pub owner_entry: bool,
    /// That entry has a model.
    pub owner_model: bool,
    /// The part came off the owner's model.
    pub detached: bool,
    /// The pick came from the archetype's.
    pub arch_pick: bool,
    /// The LOD pick's bits.
    pub lod: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneNote {
    pub id: u32,
    pub kind: i32,
    pub pos: [f32; 3],
    /// `get_orientation`'s rows (the debris' tumble, D1438).
    pub orient: [[f32; 3]; 3],
    pub dist: f32,
    pub queued: bool,
    pub lod: f32,
    pub model: bool,
    /// The instance value the cloak stored on the model's root (the
    /// opacity's bits) as the object pass finds it, before this frame's
    /// draw (D1437).
    pub ival: Option<u32>,
}

/// The type bit of a waypoint solar (`CSimple::TypeBits` bit 9).
const TYPE_WAYPOINT: u32 = 0x200;
/// The type bits `FClientSolarGameobj::Slot188` tests before it: a planet,
/// star or moon, and the kind it draws nothing for.
const TYPES_BEFORE_WAYPOINT: u32 = 0xf;
/// Beyond this distance of the player the marker grows with it.
const MARKER_NEAR: f64 = 2500.0;
/// Its size over the distance there.
const MARKER_SIZE_PER_METER: f32 = 0.0005;
/// Its largest size.
const MARKER_SIZE_MAX: f32 = 99.0;
/// The marker's colour: `G_NnPaletteArgb_679b80` in memory order.
const MARKER_COLOR: [u8; 4] = neuron_client::ui::pulse::palette::ORANGE.to_le_bytes();

/// `SolarSpheresApplyDetail`: a sphere's largest tessellation level and
/// the distance scale of its levels for the `level_of_detail` scale.
fn sphere_detail(scale: f32) -> (i32, f32) {
    let scale = f64::from(scale);
    let t = (scale + scale - 1.0).clamp(0.0, 1.0);
    let level = neuron_core::num::trunc_to_i32(3.5 - (t + t));
    #[allow(clippy::cast_precision_loss)]
    let level = level as f32;
    (neuron_core::num::trunc_to_i32(3.0 * t + 7.0), level)
}

/// The HUD's waypoint as the scene's draw finds it (`GetHudWaypoint`), and
/// what decides about its marker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaypointMark {
    /// The solar's id (`HudWaypointGetObject`).
    pub object: u32,
    /// Its spin at the draw.
    pub orientation: neuron_core::math::Matrix,
    /// `HUD_Waypoint::IsActive`.
    pub active: bool,
    /// `HUD_Waypoint::GetScale`: the marker's opacity.
    pub fade: f32,
    /// `GetClientMouseCursorDrawFlag`.
    pub cursor_drawn: bool,
    /// The `SHIP WIRES` option, which the outline is behind.
    pub outline: bool,
}

impl WaypointMark {
    /// `FClientSolarGameobj::Slot188`'s waypoint branch: the marker of the
    /// waypoint at `at` for the player's ship at `player`, or none while
    /// the waypoint is not active or the cursor not drawn.
    fn marker(
        &self,
        at: Vector,
        player: Option<Vector>,
    ) -> Option<neuron_client::engine::ModelMarker> {
        if !self.cursor_drawn || !self.active {
            return None;
        }
        let mut size = 1.0;
        if let Some(player) = player {
            let d = |a: f32, b: f32| f64::from(a) - f64::from(b);
            let (dx, dy, dz) = (d(at.x, player.x), d(at.y, player.y), d(at.z, player.z));
            let distance = ((dy * dy + dx * dx) + dz * dz).sqrt();
            if distance > MARKER_NEAR {
                let scaled = distance * f64::from(MARKER_SIZE_PER_METER);
                size = if scaled > f64::from(MARKER_SIZE_MAX) {
                    MARKER_SIZE_MAX
                } else {
                    narrow_f32(scaled)
                };
            }
        }
        let alpha = neuron_core::num::trunc_to_i32(255.0 * f64::from(self.fade)).to_le_bytes()[0];
        let [r, g, b, _] = MARKER_COLOR;
        Some(neuron_client::engine::ModelMarker {
            color: [r, g, b, alpha],
            outline: self.outline.then_some([0xff, 0x80, 0xff, alpha]),
            size,
        })
    }
}

/// `kDefaultZFar`: the far plane `EnqueueObject` picks a far solar's LOD
/// against.
const FAR_SOLAR_Z_FAR: f32 = 250_000.0;

/// The scene's models, kept from frame to frame.
#[derive(Debug)]
pub struct SpaceScene {
    /// The oracle mode notes each object's decision ([`SceneNote`]).
    pub record: bool,
    /// The debris pieces whose LOD pick cleared their +0xbc flag this
    /// frame ([`SceneFrame::frustum`]), which the caller hands to the
    /// pieces.
    pub debris_out_of_view: Vec<GameobjKey>,
    /// The objects whose effect lists the frame swept (each one's
    /// [`SpaceScene::object_swept`]), in the walk's order: the effects
    /// flag their live particles (`GameobjSweepEffectList`).
    pub effect_swept: Vec<GameobjKey>,
    /// `GetPerfOptionSlot(0)`: the applied `use_environment_maps`, which
    /// the caller sets each frame (0: no environment maps).
    pub envmap_slot: f32,
    /// The HUD's waypoint, which the caller sets each frame; `None` while
    /// there is no waypoint solar.
    pub waypoint: Option<WaypointMark>,
    /// The last update's notes, with [`SpaceScene::record`] on.
    pub notes: Vec<SceneNote>,
    /// The last update drew the jump arm (`SpaceObjDrawPass` returns
    /// before its scene's oracle records).
    pub jump_arm: bool,
    /// The last update's lighting of each drawn object, with
    /// [`SpaceScene::record`] on: its id, the radius and the flag the lights
    /// were collected with and the lighting (the oracle's `objlight`, PT15).
    pub light_notes: Vec<(u32, f32, bool, ModelLighting)>,
    /// The split pieces whose entries the last update made, with
    /// [`SpaceScene::record`] on (the port-only `piecemodel`, PT48).
    pub piece_notes: Vec<PieceNote>,
    /// `Layers[3]`: nebulae (0), basic stars (1), complex stars (2).
    layers: [Layer; 3],
    /// `CurrentQuality`.
    current_quality: i32,
    /// `DesiredQuality`.
    desired_quality: i32,
    /// The background was read from the system file.
    background_read: bool,
    /// The system was left (`StarSysLeave`): the star sphere's layer models
    /// are released at the next update, which has the models.
    layers_released: bool,
    /// The system's lights.
    pub lights: SceneLights,
    /// The system's `[Ambient]` (`G_StarSysAmbientRgb`).
    base_ambient: [u8; 3],
    /// The graph library the lights' curves come from.
    pub graphs: GraphLibrary,
    /// The archetypes' LOD companions.
    pub lods: crate::arch_lod::ArchLodDb,
    /// `SetArchLodGlobals`: the low setting and the distance scale.
    pub lod_globals: (bool, f32),
    /// The `level_of_detail` option moved while in space: the next update
    /// takes [`SpaceScene::lod_globals`] onto the models already there.
    pub lod_globals_changed: bool,
    /// The star sphere layers last handed to the engine.
    starspheres: Vec<usize>,
    /// Each object's model.
    objects: BTreeMap<GameobjKey, ObjectModel>,
    /// The archetype companions' `LodPick`, by archetype: set when an
    /// object of the archetype loads its model (`RecomputeLodPick`) and
    /// kept after it is gone, so a piece split off it reads it (PT48).
    arch_lod_picks: BTreeMap<u32, f32>,
    /// The files that did not load, each reported once.
    pub missing: Vec<Vec<u8>>,
    /// The system's stars by their solar's id (`create_id` of its
    /// nickname): each `[Object]` that names a `star`, loaded from
    /// `solar\\stararch.ini` ([`crate::star_sphere`]).
    pub stars: BTreeMap<u32, crate::star_sphere::StarSphere>,
    /// The star shapes looked up (`ResolveGlowDescShape`'s cache), by name.
    star_shapes: BTreeMap<Vec<u8>, Option<neuron_client::engine::StarShape>>,
    /// The star sphere's shapes were loaded (`LoadSolarStarArchIni`).
    star_shapes_loaded: bool,
    /// The exclusion zones' shells' models by file (`None` for one that
    /// did not load), made the first frame each is drawn.
    shells: BTreeMap<Vec<u8>, Option<usize>>,
    /// The system was left: its shells go at the next draw.
    shells_released: bool,
    /// The stars to draw this frame, in the object pass's order
    /// (`FClientSolarGameobj::Slot188`'s `DrawSimple`).
    pub star_billboards: Vec<crate::star_sphere::StarBillboard>,
    /// The billboards' alpha and scale factors (`DrawBillboard`'s `a` and
    /// `b`): 1 and 1 from a solar's `DrawSimple`; with the camera in a
    /// field, the controller's fog amount times its
    /// `sun_burnthrough_intensity`, and its `sun_burnthrough_scaler`
    /// (`DrawScene`'s star list, D1427).
    pub star_factors: (f32, f32),
    /// The system's first star (`StarSphereList`'s): its position and its
    /// glow's inner colour, for the volumetric nebula's key light.
    pub first_star: Option<([f32; 3], [f32; 3])>,
    /// The planets and moons drawn this frame, their centres and radii,
    /// which end the volumetric nebula's rays (`NoteOpaqueSphere`).
    pub planets: Vec<([f32; 3], f32)>,
    /// The stars' effects as they load (`FStarSphere::Load`'s
    /// `lens_glow`, `lens_flare` and `spines`), by their solar's id.
    pub sun_effects: BTreeMap<u32, crate::sun_effect::SunEffect>,
    /// The stars this frame, drawn or not (the star list), for their
    /// effects.
    pub sun_frame: Vec<crate::space_effects::SunFrame>,
    /// The first-person view's cockpit mesh.
    pub cockpit: crate::cockpit_pass::CockpitMesh,
}

impl Default for SpaceScene {
    fn default() -> Self {
        Self {
            record: false,
            debris_out_of_view: Vec::new(),
            effect_swept: Vec::new(),
            envmap_slot: 0.0,
            waypoint: None,
            notes: Vec::new(),
            jump_arm: false,
            light_notes: Vec::new(),
            piece_notes: Vec::new(),
            layers: Default::default(),
            current_quality: 0,
            desired_quality: DEFAULT_QUALITY,
            background_read: false,
            layers_released: false,
            lights: SceneLights::default(),
            base_ambient: [0; 3],
            graphs: GraphLibrary::default(),
            lods: crate::arch_lod::ArchLodDb::default(),
            lod_globals: (false, 1.0),
            lod_globals_changed: false,
            starspheres: Vec::new(),
            objects: BTreeMap::new(),
            arch_lod_picks: BTreeMap::new(),
            missing: Vec::new(),
            stars: BTreeMap::new(),
            star_shapes: BTreeMap::new(),
            star_shapes_loaded: false,
            shells: BTreeMap::new(),
            shells_released: false,
            star_billboards: Vec::new(),
            star_factors: (1.0, 1.0),
            first_star: None,
            planets: Vec::new(),
            sun_effects: BTreeMap::new(),
            sun_frame: Vec::new(),
            cockpit: crate::cockpit_pass::CockpitMesh::default(),
        }
    }
}

impl SpaceScene {
    /// Whether the system's `[Background]` has been read
    /// ([`Self::set_background`]).
    #[must_use]
    pub fn background_read(&self) -> bool {
        self.background_read
    }

    /// `StarSysLoadIni`'s `[Background]`: the layers' names. Only a section
    /// writes them, so a system without one shows the last one's stars
    /// (PT248).
    pub fn set_background(&mut self, background: Option<&Background>) {
        if let Some(bg) = background {
            self.set_layer_names(bg);
        }
        self.background_read = true;
    }

    /// The layers' names (`G_StarSphereBackground`), which the client keeps
    /// from one space state to the next.
    #[must_use]
    pub fn layer_names(&self) -> Background {
        Background {
            nebulae: self.layers[0].name.clone(),
            basic_stars: self.layers[1].name.clone(),
            complex_stars: self.layers[2].name.clone(),
        }
    }

    /// The names as the last space state left them ([`Self::layer_names`]).
    pub fn set_layer_names(&mut self, names: &Background) {
        self.layers[0].name.clone_from(&names.nebulae);
        self.layers[1].name.clone_from(&names.basic_stars);
        self.layers[2].name.clone_from(&names.complex_stars);
    }

    /// The system's stars (`FClientSolarGameobj`'s `star` value with
    /// `FStarSphere::Load`): each `[Object]` of `system` that names a star,
    /// by its solar's id, loaded from `star_arch` (`solar\\stararch.ini`).
    pub fn set_stars(
        &mut self,
        system: Option<&StarSystemFile>,
        path: &[u8],
        star_arch: Option<&[u8]>,
    ) {
        self.stars.clear();
        self.sun_effects.clear();
        let (Some(system), Some(arch)) = (system, star_arch) else {
            return;
        };
        for (nickname, star) in crate::star_sphere::system_stars(&system.contents, path) {
            let (sphere, _) = crate::star_sphere::StarSphere::load(arch, &star);
            let id = neuron_core::id::create_id(&nickname);
            self.stars.insert(id, sphere);
            let mut effect = crate::sun_effect::SunEffect::default();
            effect.load(arch, &star);
            self.sun_effects.insert(id, effect);
        }
    }

    /// `ResolveGlowDescShape`: a star shape by name, looked up once.
    fn star_shape(
        &mut self,
        models: &mut dyn SceneModels,
        name: &[u8],
    ) -> Option<neuron_client::engine::StarShape> {
        if let Some(found) = self.star_shapes.get(name) {
            return *found;
        }
        let found = models.star_shape(name);
        self.star_shapes.insert(name.to_vec(), found);
        found
    }

    /// `StarSysLeave`'s parts the scene keeps: the star sphere's layers
    /// released (`ClientMeshHolderRelease`, `CurrentQuality` 0; their names
    /// stay), the stars
    /// destroyed (`StarSphereDestroyAll`) and the system's lights gone
    /// (`GameLightLeaveSystem`), so the next system's `StarSysLoadIni`
    /// reads its own.
    pub fn leave_system(&mut self) {
        self.current_quality = 0;
        self.layers_released = true;
        self.background_read = false;
        self.base_ambient = [0; 3];
        self.lights.clear();
        self.stars.clear();
        self.sun_effects.clear();
        self.star_billboards.clear();
        self.sun_frame.clear();
        self.shells_released = true;
    }

    /// `StarSysLoadIni`'s parts the scene keeps: the `[Background]`, the
    /// `[Ambient]` and the `[LightSource]` lights (none without a file).
    pub fn set_system(&mut self, file: Option<&StarSystemFile>, path: &[u8]) {
        self.set_background(file.and_then(|f| f.background.as_ref()));
        self.base_ambient = file.and_then(|f| f.ambient).unwrap_or([0; 3]);
        self.lights.clear();
        if let Some(file) = file {
            self.lights.load(file, path, &mut self.graphs);
        }
    }

    /// `StarSphereApplyDetail`: the `star_sphere` performance option's
    /// value picks the layers drawn (3: nebulae and complex stars, 2:
    /// nebulae and basic stars, 1: nebulae, 0: none).
    pub fn apply_detail(&mut self, value: f32) {
        let v = f64::from(value);
        self.desired_quality = if v > 0.75 {
            3
        } else if v > 0.5 {
            2
        } else if v > 0.001 {
            1
        } else {
            0
        };
    }

    /// The frame's scene: the star sphere's layers, then each object's
    /// model posed and shown or hidden.
    pub fn update(&mut self, models: &mut dyn SceneModels, frame: &SceneFrame<'_>) {
        self.jump_arm = frame.jump_tunnel;
        // `LightGridRebuild`, each frame with `LIGHTING` on.
        if frame.lighting.lighting {
            self.lights.rebuild_grid();
        }
        // `DrawScene`'s far planes: 250000 for the far solars, and for the
        // near pass the walk's (`G_DrawCtxZFar`), which a field's core
        // clamps.
        models.set_scene_planes(frame.camera.map(|_| neuron_client::engine::ScenePlanes {
            far_pass: FAR_PASS_Z,
            near_pass: pass_far_plane(frame),
        }));
        if !self.star_shapes_loaded {
            // `LoadSolarStarArchIni`, at the space scene's load.
            self.star_shapes_loaded = true;
            models.load_star_shapes(crate::star_sphere::STAR_ARCH);
        }
        self.star_billboards.clear();
        // `DrawScene` with the camera in a field draws every star through
        // the list, with the controller's factors.
        self.star_factors = star_factors(frame.fields);
        self.first_star = None;
        self.planets.clear();

        self.sun_frame.clear();
        self.update_star_sphere(models, frame);
        self.update_objects(models, frame);
    }

    /// `StarSphereDraw` (both `[BACKGROUND]` and `STARS` on) and
    /// `StarSphereRender`: the layers the quality wants loaded, the others
    /// released, and the loaded ones drawn: basic stars, complex stars,
    /// nebulae.
    fn update_star_sphere(&mut self, models: &mut dyn SceneModels, frame: &SceneFrame<'_>) {
        // The left system's layers (`StarSysLeave`'s
        // `ClientMeshHolderRelease`).
        if std::mem::take(&mut self.layers_released) {
            for layer in &mut self.layers {
                if let Some(m) = layer.model.take() {
                    models.destroy_model(m);
                }
            }
        }
        // Not from fully inside a nebula's core (`G_FieldEnclosure == 2`),
        // but behind the volumetric nebula's haze.
        let enclosed = frame
            .fields
            .is_some_and(|f| f.fields.enclosure == 2 && !f.replaced.real_background);
        let drawn = frame.camera.is_some()
            && frame.options.background
            && frame.options.stars
            && !enclosed
            && !frame.jump_tunnel;
        if drawn && self.desired_quality != self.current_quality {
            let want: [bool; 3] = match self.desired_quality {
                1 => [true, false, false],
                2 => [true, true, false],
                3 => [true, false, true],
                _ => [false, false, false],
            };
            for (index, load) in want.into_iter().enumerate() {
                if load {
                    self.load_layer(models, index);
                } else if let Some(m) = self.layers[index].model.take() {
                    models.destroy_model(m);
                }
            }
            self.current_quality = self.desired_quality;
        }
        let order: Vec<usize> = if drawn {
            [1, 2, 0]
                .into_iter()
                .filter_map(|i| self.layers[i].model)
                .collect()
        } else {
            Vec::new()
        };
        if order != self.starspheres {
            models.set_starspheres(&order);
            self.starspheres = order;
        }
    }

    /// `StarSphereLoadLayer`: a layer without a model loads its file and
    /// is placed at its own extent's centre. A layer without a name (the
    /// system's `[Background]` leaves it out) is not tried: the reference's
    /// load of the empty name fails and reports it.
    fn load_layer(&mut self, models: &mut dyn SceneModels, index: usize) {
        let layer = &mut self.layers[index];
        if layer.model.is_some() || layer.name.is_empty() {
            return;
        }
        match models.create_model(&layer.name) {
            Some(m) => {
                let (_, centre) = models.model_extent(m);
                models.place_model(
                    m,
                    &Transform {
                        translation: centre,
                        ..Transform::IDENTITY
                    },
                );
                layer.model = Some(m);
            }
            None => {
                // "*** ERROR: couldnt create starsphere %s".
                if !self.missing.contains(&layer.name) {
                    // The dump log (the owner's `FLSpew.txt`), not stderr,
                    // which the windowed client does not keep.
                    neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::ERROR,
                        &format!(
                            "*** ERROR: couldnt create starsphere {}",
                            String::from_utf8_lossy(&layer.name)
                        ),
                    );
                    self.missing.push(layer.name.clone());
                }
            }
        }
    }

    /// `DetachInstanceInPlace`: the parts that went in place since the last
    /// update leave their object's model with all that hangs on them and
    /// are destroyed, before the frame is drawn (PT149). It comes after the
    /// frame's pieces took their parts from the models: a part that hung on
    /// one of them is the piece's by then, a piece that hung on a part has
    /// its own model. An object whose groups are whole again has its model
    /// made anew in the next update.
    fn take_vanished_parts(&mut self, models: &mut dyn SceneModels, frame: &SceneFrame<'_>) {
        let mut whole = Vec::new();
        let mut changed = Vec::new();
        for (key, object) in frame.objects.iter() {
            let Some(entry) = self.objects.get(&key) else {
                continue;
            };
            let parts = frame.view.vanished_parts(object);
            if parts.len() < entry.vanished {
                whole.push(key);
            } else if parts.len() > entry.vanished {
                changed.push((key, parts));
            }
        }
        for (key, parts) in changed {
            let Some(entry) = self.objects.get_mut(&key) else {
                continue;
            };
            entry.vanished = parts.len();
            let (model, handle) = (entry.model, entry.handle);
            let pieces: Vec<usize> = frame
                .pieces
                .iter()
                .filter(|&&(_, owner, _)| handle == Some(owner))
                .filter_map(|(piece, ..)| self.objects.get(piece)?.model)
                .collect();
            for part in parts {
                let gone = model
                    .into_iter()
                    .chain(pieces.iter().copied())
                    .find_map(|m| models.detach_part(m, part));
                if let Some(gone) = gone {
                    models.destroy_model(gone);
                }
            }
        }
        for key in whole {
            if let Some(mut entry) = self.objects.remove(&key) {
                if let Some(m) = entry.model {
                    models.destroy_model(m);
                }
                if let Some(p) = entry.pilot.take() {
                    models.destroy_model(p.model);
                }
                destroy_equipment(models, &mut entry.equipment);
            }
        }
    }

    /// `ApplyLevelOfDetail`'s applies with the globals changed: every
    /// companion's ranges again (`CliObjRecomputeLodPick`; an archetype
    /// without a model here takes them with its next one), then
    /// `SolarSpheresApplyDetail` on the planets, stars and moons. A sphere
    /// made later keeps its own detail, as in the reference.
    fn apply_level_of_detail(&mut self, models: &mut dyn SceneModels, frame: &SceneFrame<'_>) {
        let globals = self.lod_globals;
        let (max_level, lod_scale) = sphere_detail(globals.1);
        for (key, entry) in &mut self.objects {
            let object = frame.objects.get(*key);
            if let (Some(model), Some(object)) = (entry.model, object) {
                let lod = self.lods.archetypes.get(&object.archetype);
                let pick = recompute_lod_pick(models, model, lod, globals, 1);
                if !entry.piece {
                    entry.lod_pick = pick;
                    self.arch_lod_picks.insert(object.archetype, pick);
                }
                let planet = object.kind == ClientObjectKind::Solar
                    && frame
                        .view
                        .pose(object)
                        .and_then(|pose| pose.type_bits)
                        .is_some_and(|bits| bits & 7 != 0);
                if planet {
                    models.set_model_sphere_detail(model, max_level, lod_scale);
                }
            }
            if let Some(p) = &entry.pilot {
                let lod = self.lods.archetypes.get(&p.archetype);
                recompute_lod_pick(models, p.model, lod, globals, 1);
            }
            for item in &entry.equipment {
                if let Some(m) = item.model {
                    let lod = self.lods.archetypes.get(&item.archetype);
                    recompute_lod_pick(models, m, lod, globals, 0);
                }
            }
        }
        // A piece reads its archetype's pick.
        for (key, entry) in self.objects.iter_mut().filter(|(_, e)| e.piece) {
            let pick = frame
                .objects
                .get(*key)
                .and_then(|o| self.arch_lod_picks.get(&o.archetype));
            entry.lod_pick = pick.copied().unwrap_or(entry.lod_pick);
        }
    }

    /// The object pass: ships (`[OBJECTS]` and `SHIPS`), the solars within
    /// the spatial query's range of the camera and every large solar
    /// (`[OBJECTS]` and `SOLAR`; with `PLANETS` off no large solar with
    /// any of type bits 0..2); from the cockpit camera, not the player's
    /// own ship.
    ///
    /// Every ship and solar gets its model the first frame it is seen,
    /// drawn or not, as the reference's objects have their instances from
    /// their creation. A solar is large as the object database filed it at
    /// registration (its centred radius, `World::centered_radius`); a small
    /// one is found within the spatial query's range plus that radius. Its
    /// lights are found with its model's extent for the physical radius the
    /// reference reads (`Slot178`), which the client has no body for (D1418).
    fn update_objects(&mut self, models: &mut dyn SceneModels, frame: &SceneFrame<'_>) {
        let options = frame.options;
        let mut seen = Vec::new();
        self.notes.clear();
        self.light_notes.clear();
        self.piece_notes.clear();
        self.debris_out_of_view.clear();
        self.effect_swept.clear();
        if std::mem::take(&mut self.lod_globals_changed) {
            self.apply_level_of_detail(models, frame);
        }
        // `SpaceObjDrawPass`'s camera for its walk (`CameraSetNearFar`): the
        // far plane `G_SpaceDrawFar`, or inside a field's core the
        // controller's `FogFarClamp` when that is smaller, which the LOD
        // picks classify against.
        let pass_camera = frame.frustum.map(|(view, camera)| {
            let mut camera = *camera;
            camera.z_far = pass_far_plane(frame);
            (view, camera)
        });
        for (key, object) in frame.objects.iter() {
            let ship = object.kind == ClientObjectKind::Ship;
            // The projectiles (manager kinds 4 to 6: missiles, mines and
            // counter-measures), enqueued as ships are behind
            // "PROJECTILES"; a bullet (kind 3) is an effect.
            let projectile = matches!(
                object.kind,
                ClientObjectKind::Guided
                    | ClientObjectKind::Mine
                    | ClientObjectKind::CounterMeasure
            );
            // Debris (manager kind 10, `CreateDebrisGameobjForObject`'s
            // objects): enqueued as a ship is, behind "DEBRIS" (D1438).
            let debris = object.kind == ClientObjectKind::Object;
            // Loot (manager kind 7): enqueued as debris is, behind "DEBRIS"
            // (D1432), with its archetype's model.
            let loot = object.kind == ClientObjectKind::Loot;
            let solar = object.kind == ClientObjectKind::Solar;
            if !ship && !projectile && !debris && !loot && !solar {
                continue;
            }
            let Some(pose) = frame.view.pose(object) else {
                continue;
            };
            seen.push(key);
            let own = own_nebula(frame, key);
            // The world object the entry draws follows the client's record,
            // which the server's reap may have handed over (O64) since the
            // entry was made: a piece split off it later names the new
            // handle (ng1's dome girders, PT48).
            if let Some(entry) = self.objects.get_mut(&key) {
                entry.handle = object.handle;
            }
            // A piece split off an object draws the part it took from the
            // owner's model (`DetachInstance`), posed from the world as any
            // object; other debris loads its archetype's model below.
            if debris
                && !self.objects.contains_key(&key)
                && let Some(&(_, owner, part)) = frame.pieces.iter().find(|p| p.0 == key)
            {
                // The owner's entry by its world object: a shatter's owner
                // has left the client's objects on the frame its pieces
                // appear, but its entry stays until this update's end (PT48).
                let owner_entry = self
                    .objects
                    .values()
                    .find(|e| e.handle.is_some() && e.handle == Some(owner));
                let owner_model = owner_entry.and_then(|e| e.model);
                // The piece keeps its owner's archetype, whose companion
                // holds the LOD pick (`FCliObj::LodPick`, PT48): the
                // archetype's, else the owner's, -1 without one.
                let arch_pick = self.arch_lod_picks.get(&object.archetype).copied();
                let lod_pick = arch_pick
                    .or_else(|| owner_entry.map(|e| e.lod_pick))
                    .unwrap_or(-1.0);
                let owner_found = owner_entry.is_some();
                let model = owner_model.and_then(|m| models.detach_part(m, part));
                if self.record {
                    self.piece_notes.push(PieceNote {
                        key: key.watch(),
                        owner: owner.to_key(),
                        part,
                        owner_registered: frame
                            .objects
                            .iter()
                            .any(|(_, o)| o.handle == Some(owner)),
                        owner_entry: owner_found,
                        owner_model: owner_model.is_some(),
                        detached: model.is_some(),
                        arch_pick: arch_pick.is_some(),
                        lod: lod_pick.to_bits(),
                    });
                }
                let extent = model.map_or(0.0, |m| models.model_extent(m).0);
                self.objects.insert(
                    key,
                    ObjectModel {
                        handle: object.handle,
                        model,
                        extent,
                        lod_pick,
                        piece: true,
                        visible: true,
                        swept: false,
                        cloaked: None,
                        envmap: frame.view.envmap(object),
                        equipment: Vec::new(),
                        pilot: None,
                        vanished: 0,
                        moving: !frame.view.moving_parts(object).is_empty(),
                    },
                );
            }
            let entry = self.objects.entry(key).or_insert_with(|| {
                let model = frame
                    .view
                    .model_file(object)
                    .filter(|f| !f.is_empty())
                    .and_then(|file| {
                        let materials = frame.view.material_files(object);
                        let made = models.create_model_with_materials(&file, &materials);
                        if made.is_none() && !self.missing.contains(&file) {
                            neuron_core::diag::dump(
                                neuron_core::diag::DumpFlags::WARNING,
                                &format!(
                                    "*** WARNING: no model for object {} ({})",
                                    object.id,
                                    String::from_utf8_lossy(&file)
                                ),
                            );
                            self.missing.push(file);
                        }
                        made
                    });
                let extent = model.map_or(0.0, |m| models.model_extent(m).0);
                // `RecomputeLodPick`: the archetype's ranges onto the model's
                // parts, the largest the object's cull distance.
                let lod_pick = model.map_or(-1.0, |m| {
                    let lod = self.lods.archetypes.get(&object.archetype);
                    recompute_lod_pick(models, m, lod, self.lod_globals, 1)
                });
                if model.is_some() {
                    self.arch_lod_picks.insert(object.archetype, lod_pick);
                }
                // `FClientShipGameobj::Slot170`'s pilot.
                let pilot = (ship && model.is_some())
                    .then(|| make_pilot(models, frame, object, &self.lods, self.lod_globals))
                    .flatten();
                ObjectModel {
                    handle: object.handle,
                    model,
                    extent,
                    lod_pick,
                    piece: false,
                    visible: true,
                    swept: false,
                    cloaked: None,
                    envmap: frame.view.envmap(object),
                    equipment: Vec::new(),
                    pilot,
                    vanished: 0,
                    moving: !frame.view.moving_parts(object).is_empty(),
                }
            });
            let ival = entry.cloaked;
            let note = |queued: bool, lod: f32, model: bool| SceneNote {
                id: object.id,
                kind: object.kind as i32,
                pos: [pose.position.x, pose.position.y, pose.position.z],
                orient: pose.orientation.m,
                dist: frame
                    .camera
                    .map_or(-1.0, |camera| distance(camera, pose.position)),
                queued,
                lod,
                model,
                ival,
            };
            let radius = pose.radius;
            let type_bits = pose.type_bits.unwrap_or(0);
            let large = frame.objects.is_large_solar(key);
            // The objects `SpaceObjDrawPass` hands `EnqueueObject` (and so
            // the oracle's `spaceobj` records): a small solar from the
            // object DB's spatial fill around the camera (which holds no
            // waypoint: its type bits are out of the partition's mask), the
            // HUD's waypoint at any distance, the large solars, and the
            // ship, projectile and debris walks, each behind its options.
            let waypoint =
                solar && type_bits & (TYPE_WAYPOINT | TYPES_BEFORE_WAYPOINT) == TYPE_WAYPOINT;
            let mark = self.waypoint.filter(|w| waypoint && w.object == object.id);
            let visited = frame.camera.is_some_and(|camera| {
                options.objects
                    && if ship {
                        options.ships
                    } else if projectile {
                        options.projectiles
                    } else if debris || loot {
                        options.debris
                    } else if waypoint {
                        options.solar && mark.is_some()
                    } else if large {
                        options.solar && (options.planets || type_bits & 7 == 0)
                    } else {
                        options.solar
                            && distance(camera, pose.position) <= SPATIAL_UPDATE_RADIUS + radius
                    }
            });
            let Some(model) = entry.model else {
                if self.record && visited && !frame.jump_tunnel {
                    self.notes.push(note(false, -1.0, false));
                }
                continue;
            };
            // `Slot178`'s sphere, which `GameobjPickLod` classifies against
            // the view: a solar with a star its glow's extent, the physical
            // sphere (radius and world centre), a planet, star or moon
            // solar's instance extent
            // (`FClientSolarGameobj::Slot178`, type `& 7`); without the
            // world's answer the model's extent about the position.
            let physical = frame.view.physical_sphere(object);
            // A solar with a star: the star's largest glow scale about the
            // star's owner (`StarSphereMaxGlowScale`, PT48).
            let star_radius = if solar {
                self.stars
                    .get(&object.id)
                    .map(crate::star_sphere::StarSphere::max_glow_scale)
            } else {
                None
            };
            let (pick_radius, pick_centre) = if let Some(radius) = star_radius {
                (radius, pose.position)
            } else if solar && type_bits & 7 != 0 {
                (entry.extent, pose.position)
            } else {
                physical.unwrap_or((radius, pose.position))
            };
            let drawn = visited && !(ship && frame.first_person && frame.player == Some(key));
            // `EnqueueObject`: at or past the draw range only a solar is
            // enqueued (in the far bucket).
            let drawn = drawn
                && (solar
                    || frame.camera.is_none_or(|camera| {
                        let d = distance_sq(camera, pose.position);
                        d < f64::from(frame.draw_range) * f64::from(frame.draw_range)
                    }));
            // `FClientDebrisGameobj::Slot17c`: an enqueued piece whose LOD
            // pick (`GameobjPickLod`: `Slot178`'s sphere, its centre
            // through the view) classifies outside the view (low word below
            // 3) or past its `LodPick` (high word 2: not inside
            // `distance_render` when that is above 0, and past the `LodPick`)
            // clears its +0xbc flag, after which a vanishing piece ends once
            // it has lived its minimum lifetime (D1412, D1438).
            if debris
                && drawn
                && !frame.jump_tunnel
                && field_keeps(frame, &pose, own, true, 0.0)
                && let Some((view, camera)) = &pass_camera
            {
                let distance_render = frame.view.distance_render(object);
                if debris_pick_clears_flag(
                    camera,
                    transform_xform(view, pick_centre),
                    pick_radius,
                    distance_render,
                    entry.lod_pick,
                ) {
                    self.debris_out_of_view.push(key);
                }
            }
            // `GameobjPickLod`'s high word (PT41): outside the companion's
            // `distance_render` (when above 0) and beyond its `LodPick` it is
            // 2, and the object is neither enqueued nor drawn; inside
            // `distance_render` the pick ends before the `LodPick` is read.
            // The distance is the pick sphere's centre through the view.
            let distance_render = frame.view.distance_render(object);
            let pick_distance = pass_camera
                .as_ref()
                .map(|(view, _)| view_distance_sq(transform_xform(view, pick_centre)))
                .or_else(|| {
                    frame
                        .camera
                        .map(|camera| f64::from(narrow_f32(distance_sq(camera, pick_centre))))
                });
            let drawn = drawn
                && pick_distance
                    .is_none_or(|d| lod_high_word(d, distance_render, entry.lod_pick) < 2);
            // What `EnqueueObject` takes off a near object's distance: the
            // radius of a planet or moon (type `& 7`) without a star.
            let planet_radius = if solar && type_bits & 7 != 0 && star_radius.is_none() {
                radius
            } else {
                0.0
            };
            let drawn = drawn && field_keeps(frame, &pose, own, !solar, planet_radius);
            // `FClientEquippedObj::Slot17c`: cloaked to 1 or more, an
            // equipped object picks no LOD and is not drawn.
            let cloak = frame.view.cloak_percent(object);
            let drawn = drawn && !cloak.is_some_and(|c| c >= 1.0);
            // `SpaceObjDrawPass`'s jump arm draws the player's ship alone
            // (its `Slot188`, which draws nothing from the cockpit camera),
            // and no star.
            let drawn = if frame.jump_tunnel {
                frame.player == Some(key) && frame.camera.is_some() && !frame.first_person
            } else {
                drawn
            };
            // `EnqueueObject` queues a node only when the object's LOD pick
            // finds it in the view (`ClassifySphere` at 3 or above), a far
            // solar's against the 250000 far plane.
            let queued = drawn
                && pass_camera.as_ref().is_none_or(|(view, camera)| {
                    let far = frame.camera.is_some_and(|c| {
                        distance_sq(c, pose.position)
                            >= f64::from(frame.draw_range) * f64::from(frame.draw_range)
                    });
                    let mut camera = *camera;
                    if far {
                        camera.z_far = FAR_SOLAR_Z_FAR;
                    }
                    let centre = transform_xform(view, pick_centre);
                    camera.classify_sphere([centre.x, centre.y, centre.z], pick_radius) >= 3
                });
            // `GameobjSubmitDraw` sweeps the object's effect list
            // (`GameobjSweepEffectList`, which links its running lights for
            // the effect walk's tick and draw) only for a LOD whose high
            // word is below 1: `GameobjPickLod` sets it to 1 at or past
            // the companion's `distance_render` (when above 0). The jump
            // arm's own draw of the player's ship comes here too (the
            // ship's `Slot188` ends in `GameobjSubmitDraw` with a cached
            // LOD of low word 0, so the pick is made afresh): its engine
            // fire is linked for the arm's walk of type 0x1b.
            entry.swept = queued
                && (distance_render <= 0.0
                    || frame.camera.is_none_or(|camera| {
                        let d = f64::from(narrow_f32(distance_sq(camera, pick_centre)));
                        d < f64::from(distance_render) * f64::from(distance_render)
                    }));
            // The jump arm draws the player's ship without the walk: no
            // object is recorded.
            if self.record && visited && !frame.jump_tunnel {
                self.notes.push(note(queued, entry.lod_pick, true));
            }
            // A waypoint draws its marker without `GameobjSubmitDraw`.
            entry.swept &= !waypoint;
            // The swept list's live particle effects take the head flag
            // (`GameobjSweepEffectList`).
            if entry.swept {
                self.effect_swept.push(key);
            }
            // `FClientSolarGameobj::Slot188`: a solar with a star draws the
            // star (with `SUN` on, `DrawSimple`) and never its model.
            if solar && let Some(star) = self.stars.get(&object.id).cloned() {
                self.first_star
                    .get_or_insert((pose.position.to_words(), star.glow.inner_color));
                let names = self.sun_effects.get(&object.id).map(|effect| {
                    (
                        effect.glow.shape.clone(),
                        effect.spines.shape.clone(),
                        effect.flare.shape.clone(),
                    )
                });
                if let Some((corona, spines, flare)) = names {
                    let corona_shape = self.star_shape(models, &corona);
                    let spines_shape = self.star_shape(models, &spines);
                    let flare_shape = self.star_shape(models, &flare);
                    self.sun_frame.push(crate::space_effects::SunFrame {
                        id: object.id,
                        position: pose.position.to_words(),
                        radius: star.radius,
                        zone_target: 0.0,
                        corona_shape,
                        spines_shape,
                        flare_shape,
                    });
                }
                // In a field `DrawScene`'s list draws every star (D1427).
                let enclosed = !frame.jump_tunnel
                    && frame
                        .fields
                        .is_some_and(|f| f.fields.enclosure != 0 && f.fields.controller.is_some());
                // Its solar's own node (a star takes nothing off the key), as
                // any object's only within the pass's far plane: in a nebula
                // that ends with the fog (PT301).
                let node = frame
                    .camera
                    .filter(|_| queued && options.sun)
                    .map(|camera| {
                        let raw = distance_sq(camera, pose.position);
                        let key = narrow_f32(raw);
                        let range = f64::from(frame.draw_range);
                        let pass = if raw >= range * range {
                            neuron_client::engine::ModelPass::Far
                        } else {
                            near_pass(frame, own, key, false)
                        };
                        (pass, key)
                    });
                if (queued && options.sun) || enclosed {
                    let glow_shape = self.star_shape(models, &star.glow.shape);
                    let center_shape = match &star.center {
                        Some(c) => self.star_shape(models, &c.shape),
                        None => None,
                    };
                    self.star_billboards
                        .push(crate::star_sphere::StarBillboard {
                            position: pose.position.to_words(),
                            star,
                            glow_shape,
                            center_shape,
                            node,
                        });
                }
                if let Some(entry) = self.objects.get_mut(&key)
                    && entry.visible
                {
                    models.set_model_visible(model, false);
                    entry.visible = false;
                }
                continue;
            }
            // `EnqueueObject`'s bucket: at or past the draw range the far
            // bucket, else a near one; the key is the squared distance,
            // less a planet's squared radius in the near pass.
            let bucket = || {
                frame.camera.map(|camera| {
                    let raw = distance_sq(camera, pose.position);
                    if raw >= f64::from(frame.draw_range) * f64::from(frame.draw_range) {
                        (neuron_client::engine::ModelPass::Far, narrow_f32(raw))
                    } else {
                        let key = near_key(raw, planet_radius);
                        (near_pass(frame, own, key, frame.view.veilborn(object)), key)
                    }
                })
            };
            // `FClientSolarGameobj::Slot188`: a waypoint draws the HUD's
            // marker, under the lights of the object drawn before it, and
            // never its model as it is.
            if waypoint {
                let marker = mark.filter(|_| queued).and_then(|mark| {
                    let player = frame
                        .player
                        .and_then(|key| frame.objects.get(key))
                        .and_then(|o| frame.view.pose(o))
                        .map(|p| p.position);
                    Some((mark, mark.marker(pose.position, player)?))
                });
                let show = marker.is_some();
                if let Some((mark, marker)) = marker {
                    models.set_model_pass(model, bucket());
                    models.place_model(model, &Transform::new(mark.orientation, pose.position));
                    models.set_model_marker(model, Some(marker));
                }
                if show != entry.visible {
                    models.set_model_visible(model, show);
                    entry.visible = show;
                }
                continue;
            }
            if drawn {
                if solar && type_bits & 7 != 0 {
                    self.planets.push((pick_centre.to_words(), pick_radius));
                }
                let pass = bucket();
                models.set_model_pass(model, pass);
                // The reference draws the world's own instances, so a part
                // stands where the animations moved its joint (PT150).
                if entry.moving {
                    models.set_model_part_joints(model, &frame.view.moving_parts(object));
                }
                models.place_model(model, &Transform::new(pose.orientation, pose.position));
                // `EquippedObjSubmitDraw`: cloaked above 0, `1 - cloak` as the
                // root's instance value (the Veilborn skin and the cloak
                // material fade by it) and, unless the archetype is
                // `veilborn`, the cloak material over the model; back at 0
                // the value goes (+0xe0).
                let mut cloak_override = false;
                match cloak {
                    Some(c) if c > 0.0 => {
                        let opacity = (1.0 - f64::from(c)) as f32;
                        cloak_override = !frame.view.veilborn(object);
                        models.set_model_cloak(model, Some(opacity), cloak_override);
                        entry.cloaked = Some(opacity.to_bits());
                    }
                    _ if entry.cloaked.is_some() => {
                        models.set_model_cloak(model, None, false);
                        entry.cloaked = None;
                    }
                    _ => {}
                }
                // `GameobjSubmitDraw`'s environment map: perf slot 0 above
                // 0 (`use_environment_maps`), the LOD's high word below 1
                // (no `distance_render`, or the camera closer than it), no
                // override from the cloak and an `envmap_material`: the
                // name as the root's instance value and `EnvMapMaterial`
                // over the model's draw.
                let mut hull_envmap = None;
                if let Some((name, distance_render)) = &entry.envmap {
                    let near = *distance_render <= 0.0
                        || frame.camera.is_some_and(|camera| {
                            let d = f64::from(narrow_f32(distance_sq(camera, pose.position)));
                            d < f64::from(*distance_render) * f64::from(*distance_render)
                        });
                    let envmap = self.envmap_slot > 0.0 && near && !cloak_override;
                    hull_envmap = envmap.then_some(name.as_slice());
                    models.set_model_envmap(model, hull_envmap);
                }
                // `GameobjSubmitDraw`'s flags: every object but the
                // player's ship picks its level by the switch distances
                // (8); the player's ship draws its first level above the
                // 0.75 scale (0), else the second, bound (`BindRendererLods`
                // with 1) and kept (0x80).
                let (draw_flags, bind) = if frame.player != Some(key) {
                    (DRAW_PICK_SWITCH, None)
                } else if f64::from(self.lod_globals.1)
                    .partial_cmp(&0.75)
                    .is_none_or(|o| o == std::cmp::Ordering::Greater)
                {
                    (0, None)
                } else {
                    (DRAW_KEEP_CURRENT, Some(1))
                };
                models.set_model_draw(model, draw_flags, bind.map(LodBind::Root));
                // `GameobjUpdateDrawLighting`: the object's lights at its
                // position and radius; the caller flag only matters for
                // lights a caller flagged, which the system's are not.
                // `GameobjUpdateDrawLighting`'s radius is `Slot178`'s: the
                // physical radius, else the model's extent; a planet, star
                // or moon solar's (`FClientSolarGameobj::Slot178`, type
                // `& 7`) is its instance's extent (`GetInstanceExtent`).
                let light_radius = if solar && type_bits & 7 != 0 {
                    entry.extent
                } else {
                    physical.map_or(entry.extent, |(r, _)| r)
                };
                let pos = pose.position.to_words();
                let light_flag = frame.lighting.effects_light(type_bits);
                // `FClientShipGameobj::Slot184`: the player's ship in the
                // tunnel has its jump's ambient and light alone.
                let lighting = if frame.jump_tunnel && frame.player == Some(key) {
                    SceneLights::tunnel_lighting(
                        &frame.tunnel_lighting,
                        pos,
                        self.base_ambient,
                        frame.lighting,
                        frame.now,
                    )
                } else {
                    let nebula = object_nebula(frame, own, pos);
                    self.lights.object_lighting_in(
                        pos,
                        light_radius,
                        light_flag,
                        self.base_ambient,
                        frame.lighting,
                        frame.now,
                        nebula.as_ref(),
                    )
                };
                sync_equipment(
                    models,
                    frame,
                    object,
                    &mut entry.equipment,
                    pass,
                    &lighting,
                    entry
                        .cloaked
                        .map(|bits| (f32::from_bits(bits), cloak_override)),
                    &self.lods,
                    self.lod_globals,
                    OwnerDraw {
                        flags: draw_flags,
                        bind,
                        envmap: hull_envmap,
                    },
                );
                // `GameobjSubmitDraw` lights (and the oracle's `objlight`
                // records) only an object its LOD pick finds in the view:
                // the ones queued, a far solar by its own far plane.
                // `FClientShipGameobj::Slot188`'s pilot: with `SHIPS` on and
                // the LOD's low word 3 or above and its high word below 1
                // (the object swept), the lighting again (`Slot184`, which
                // writes `objlight` a second time), the root's instance
                // value when cloaked, and the pilot drawn at the ship's
                // frame times its own, picking by the switch distances.
                if let Some(p) = entry.pilot.as_mut() {
                    let show = options.ships && entry.swept;
                    if show {
                        if self.record && queued {
                            self.light_notes.push((
                                object.id,
                                light_radius,
                                light_flag,
                                lighting.clone(),
                            ));
                        }
                        models.set_model_lighting(p.model, Some(lighting.clone()));
                        match entry.cloaked {
                            Some(bits) => models.set_model_cloak(
                                p.model,
                                Some(f32::from_bits(bits)),
                                cloak_override,
                            ),
                            None => models.set_model_cloak(p.model, None, false),
                        }
                        // `Slot188` draws the pilot before the hull, whose
                        // cockpit glass writes depth: the next key above
                        // the hull's, as a pass is drawn far to near.
                        let before = pass.map(|(pass, key)| (pass, key.next_up()));
                        models.set_model_pass(p.model, before);
                        let at = neuron_core::math::mul_transform(
                            &Transform::new(pose.orientation, pose.position),
                            &p.local,
                        );
                        models.place_model(p.model, &at);
                        models.set_model_draw(p.model, DRAW_PICK_SWITCH, None);
                    }
                    if show != p.visible {
                        models.set_model_visible(p.model, show);
                        p.visible = show;
                    }
                }
                if self.record && queued {
                    self.light_notes
                        .push((object.id, light_radius, light_flag, lighting.clone()));
                }
                models.set_model_lighting(model, Some(lighting));
            } else if let Some(p) = entry.pilot.as_mut()
                && p.visible
            {
                models.set_model_visible(p.model, false);
                p.visible = false;
            }
            // An object out of the view is neither lit nor drawn: its lights
            // would colour what is drawn after it without lights of its own,
            // the waypoint's marker (PT295).
            for item in &mut entry.equipment {
                if let Some(m) = item.model
                    && queued != item.visible
                {
                    models.set_model_visible(m, queued);
                    item.visible = queued;
                }
            }
            if queued != entry.visible {
                models.set_model_visible(model, queued);
                entry.visible = queued;
            }
        }
        self.take_vanished_parts(models, frame);
        self.objects.retain(|key, entry| {
            let keep = seen.contains(key);
            if !keep {
                if let Some(m) = entry.model {
                    models.destroy_model(m);
                }
                if let Some(p) = entry.pilot.take() {
                    models.destroy_model(p.model);
                }
                destroy_equipment(models, &mut entry.equipment);
            }
            keep
        });
    }

    fn release_shells(&mut self, models: &mut dyn SceneModels) {
        self.shells_released = false;
        for m in std::mem::take(&mut self.shells).into_values().flatten() {
            models.destroy_model(m);
        }
    }

    /// `DrawExclusionShell`'s placement of the shell of the pocket the
    /// camera is in (its model file and pose), or none: the model made the
    /// first time and kept out of the passes, its matrix and user data set.
    /// The model to draw at the shell's place in the drain.
    pub fn place_shell(
        &mut self,
        models: &mut dyn SceneModels,
        shell: Option<(&[u8], crate::environment::fields::ShellPose)>,
    ) -> Option<usize> {
        if self.shells_released {
            self.release_shells(models);
        }
        let (path, pose) = shell?;
        let model = match self.shells.get(path) {
            Some(model) => *model,
            None => {
                let model = models.create_model(path);
                if let Some(m) = model {
                    models.set_model_visible(m, false);
                }
                self.shells.insert(path.to_vec(), model);
                model
            }
        }?;
        models.set_model_user_floats(model, pose.user);
        models.place_model(model, &pose.transform);
        Some(model)
    }

    /// The space state's end (`DestroySpaceState`, and the star sphere's
    /// release when the system is left): every model destroyed.
    pub fn release(&mut self, models: &mut dyn SceneModels) {
        models.set_scene_planes(None);
        if !self.starspheres.is_empty() {
            models.set_starspheres(&[]);
            self.starspheres.clear();
        }
        for layer in &mut self.layers {
            if let Some(m) = layer.model.take() {
                models.destroy_model(m);
            }
        }
        self.current_quality = 0;
        self.release_shells(models);
        self.cockpit.release(models);
        for (_, mut entry) in std::mem::take(&mut self.objects) {
            if let Some(m) = entry.model {
                models.destroy_model(m);
            }
            if let Some(p) = entry.pilot.take() {
                models.destroy_model(p.model);
            }
            destroy_equipment(models, &mut entry.equipment);
        }
    }

    /// Whether the frame draws the object's model.
    #[must_use]
    pub fn object_drawn(&self, key: GameobjKey) -> bool {
        self.objects
            .get(&key)
            .is_some_and(|e| e.model.is_some() && e.visible)
    }

    /// Whether the frame swept the object's effect list
    /// (`GameobjSubmitDraw`'s `GameobjSweepEffectList`): its running
    /// lights tick their blink and draw their flares.
    #[must_use]
    pub fn object_swept(&self, key: GameobjKey) -> bool {
        self.objects.get(&key).is_some_and(|e| e.swept)
    }

    /// Whether the frame shows the object's pilot mesh.
    #[must_use]
    pub fn pilot_drawn(&self, key: GameobjKey) -> bool {
        self.objects
            .get(&key)
            .and_then(|e| e.pilot.as_ref())
            .is_some_and(|p| p.visible)
    }

    /// The engine model of the object's pilot mesh, when it has one.
    #[must_use]
    pub fn pilot_model(&self, key: GameobjKey) -> Option<usize> {
        self.objects
            .get(&key)
            .and_then(|e| e.pilot.as_ref())
            .map(|p| p.model)
    }

    /// How many of the object's mounted items' models the frame draws
    /// (D1418, PT14).
    #[must_use]
    pub fn equipment_drawn(&self, key: GameobjKey) -> usize {
        self.objects.get(&key).map_or(0, |e| {
            e.equipment
                .iter()
                .filter(|i| i.model.is_some() && i.visible && e.visible)
                .count()
        })
    }

    /// The system's `[Ambient]` colour (`StarSysLoadIni`), 0 before it.
    #[must_use]
    pub fn base_ambient(&self) -> [u8; 3] {
        self.base_ambient
    }

    /// The target view's wireframes of the object `key` (the object `id`,
    /// its root instance `root` in the shared world's scene): its model's
    /// parts, then each mounted item's model's, every vertex put in the
    /// root's space (the items' through their instances' transforms in the
    /// world's scene); `None` without the object's model.
    pub fn view_wires(
        &self,
        key: GameobjKey,
        id: u32,
        root: Option<neuron_core::scene::InstanceId>,
        scene: &neuron_core::scene::Engine,
        models: &mut dyn SceneModels,
    ) -> Option<crate::hud::target::part_cache::ViewWires> {
        use crate::hud::target::part_cache::{PartKey, SourcePart, ViewWires};
        let entry = self.objects.get(&key)?;
        let model = entry.model?;
        let mut parts: Vec<SourcePart> = models
            .model_wire_parts(model)
            .into_iter()
            .map(|p| SourcePart {
                key: PartKey::Part(p.name_crc),
                parent: p.parent,
                vertices: p.vertices,
                indices: p.indices,
            })
            .collect();
        let root_xform = scene.instance_transform(root);
        for item in &entry.equipment {
            let Some(m) = item.model else {
                continue;
            };
            let xform = scene.instance_transform(Some(item.instance));
            let base = parts.len();
            for (i, p) in models.model_wire_parts(m).into_iter().enumerate() {
                let vertices = p
                    .vertices
                    .iter()
                    .map(|&v| {
                        neuron_core::math::inverse_transform(
                            &root_xform,
                            neuron_core::math::transform_xform(&xform, v),
                        )
                    })
                    .collect();
                parts.push(SourcePart {
                    key: if i == 0 {
                        PartKey::Equip(item.id)
                    } else {
                        PartKey::EquipPart(item.id, p.name_crc)
                    },
                    parent: p.parent.map(|q| q + base),
                    vertices,
                    indices: p.indices,
                });
            }
        }
        Some(ViewWires { id, parts })
    }

    /// The models of the objects (for tests and reports).
    #[must_use]
    pub fn object_model(&self, key: GameobjKey) -> Option<usize> {
        self.objects.get(&key).and_then(|e| e.model)
    }
}

/// `DrawScene`'s star list factors (D1427): with the camera in a field
/// (enclosure 1 or 2), `a` the controller's fog amount times its
/// `sun_burnthrough_intensity` (stored as a float), `b` its
/// `sun_burnthrough_scaler`; 1 and 1 (a solar's `DrawSimple`) otherwise.
fn star_factors(fields: Option<&crate::space_effects::FieldFrame>) -> (f32, f32) {
    let controller = fields.and_then(|f| {
        (f.fields.enclosure != 0)
            .then_some(f.fields.controller)
            .flatten()
            .and_then(|i| f.nebulae.get(i))
    });
    controller.map_or((1.0, 1.0), |n| {
        let [intensity, scaler] = n.sun_burnthrough;
        (
            (f64::from(n.fog_amount) * f64::from(intensity)) as f32,
            scaler,
        )
    })
}

/// What the owner's `RenderInstance` hands down to its mounted items: its
/// flags, the level `BindRendererLods` bound its tree to, and the
/// environment map over its draw (`Extra`, whose name the material takes
/// from the tree's root).
#[derive(Clone, Copy, Debug)]
struct OwnerDraw<'a> {
    flags: u32,
    bind: Option<i32>,
    envmap: Option<&'a [u8]>,
}

/// The models of `object`'s mounted items for a frame it is drawn
/// (D1418, PT5): the world's items each get their archetype's model once
/// (and lose it when the item goes), then take the world's joint
/// parameters below the item's root (a turret's aim), its instance's world
/// transform, the owner's pass, lights, cloak, environment map and level
/// flags, as the reference's child instances are drawn with their owner's
/// tree (PT120): on the player's ship at the low setting each item's parts
/// are bound to the second level, and a part of a single level is not
/// drawn.
#[allow(clippy::too_many_arguments)]
fn sync_equipment(
    models: &mut dyn SceneModels,
    frame: &SceneFrame<'_>,
    object: &crate::objects::ClientObject,
    items: &mut Vec<EquipmentDraw>,
    pass: Option<(neuron_client::engine::ModelPass, f32)>,
    lighting: &ModelLighting,
    cloak: Option<(f32, bool)>,
    lods: &crate::arch_lod::ArchLodDb,
    lod_globals: (bool, f32),
    owner: OwnerDraw<'_>,
) {
    let wanted = frame.view.equipment_models(object);
    let same = |d: &EquipmentDraw, w: &crate::objects::EquipmentModel| {
        d.id == w.id && d.archetype == w.archetype && d.instance == w.instance
    };
    items.retain(|d| {
        let keep = wanted.iter().any(|w| same(d, w));
        if !keep && let Some(m) = d.model {
            models.destroy_model(m);
        }
        keep
    });
    for w in &wanted {
        if !items.iter().any(|d| same(d, w)) {
            let model = models.create_model_with_materials(&w.file, &w.materials);
            // `RecomputeLodPick` on the item's companion: its archetype's
            // ranges onto the model's parts, not a solar or a ship (the root
            // selection's flag 0).
            if let Some(m) = model {
                recompute_lod_pick(models, m, lods.archetypes.get(&w.archetype), lod_globals, 0);
            }
            items.push(EquipmentDraw {
                id: w.id,
                archetype: w.archetype,
                instance: w.instance,
                model,
                visible: true,
            });
        }
    }
    for item in items.iter() {
        let Some(m) = item.model else {
            continue;
        };
        let Some(transform) = frame.view.instance_transform(item.instance) else {
            continue;
        };
        models.set_model_joint_params(m, &frame.view.instance_joint_params(item.instance));
        models.set_model_pass(m, pass);
        models.place_model(m, &transform);
        match cloak {
            Some((opacity, material)) => models.set_model_cloak(m, Some(opacity), material),
            None => models.set_model_cloak(m, None, false),
        }
        if owner.envmap.is_some() {
            models.set_model_envmap(m, owner.envmap);
        }
        models.set_model_draw(m, owner.flags, owner.bind.map(LodBind::Child));
        models.set_model_lighting(m, Some(lighting.clone()));
    }
}

/// The mounted items' models destroyed.
fn destroy_equipment(models: &mut dyn SceneModels, items: &mut Vec<EquipmentDraw>) {
    for item in items.drain(..) {
        if let Some(m) = item.model {
            models.destroy_model(m);
        }
    }
}

/// `Slot18c`: the nebula an object keeps and its depth in it
/// ([`ClientObjects::own_nebula`]); none without the frame's fields.
pub(crate) fn own_nebula(frame: &SceneFrame<'_>, key: GameobjKey) -> (Option<usize>, f32) {
    frame.fields.map_or((None, 0.0), |f| {
        frame.objects.own_nebula(key, &f.nebulae, f.options)
    })
}

/// What `StarSysApplyObjectLighting` takes from an object's own nebula (its
/// `DrawStateA` and `DrawStateB`, [`own_nebula`]): its ambient
/// bytes, the object's depth, and its fog (`FogApplyColorAndRange` of the
/// fog colour, the frame's fog start and `FogFactor` at the point `fogged`,
/// the lit sphere's centre). None outside every nebula, or without the frame's fields.
pub(crate) fn object_nebula(
    frame: &SceneFrame<'_>,
    (nebula, depth): (Option<usize>, f32),
    fogged: [f32; 3],
) -> Option<crate::scene_lights::ObjectNebula> {
    let fields = frame.fields?;
    let index = nebula?;
    let n = fields.nebulae.get(index)?;
    let [r, g, b] = n.fog_color.map(|c| {
        u32::try_from(neuron_core::num::trunc_to_i32(f64::from(c) * 255.0).clamp(0, 0xff))
            .unwrap_or(0)
    });
    Some(crate::scene_lights::ObjectNebula {
        ambient: n.ambient,
        depth,
        fog: (!fields.replaced.of(index).object_fog).then(|| {
            neuron_client::engine::light::ModelFog {
                color: 0xff00_0000 | r << 16 | g << 8 | b,
                start: n.fog_near_now,
                end: n.fog_end_at(fogged),
            }
        }),
    })
}

/// `EnqueueObject`'s field rules for an object the other tests keep: past
/// the draw range a solar is dropped inside a field's core or inside a
/// nebula of its own; nearer, with a field controller, the object's own
/// nebula and its depth in it (`Slot18c`, [`own_nebula`]) decide: in another nebula deeper than 0.25 it is dropped (and
/// otherwise counts as outside); fully inside the controller's core only
/// objects in it are kept, outside it only those not fully in it, and
/// partly inside those not fully in it or within the field's radius by
/// their [`near_key`] (PT244), which `planet_radius` goes into.
fn field_keeps(
    frame: &SceneFrame<'_>,
    pose: &crate::objects::ObjectPose,
    (nebula, depth): (Option<usize>, f32),
    ship: bool,
    planet_radius: f32,
) -> bool {
    let Some(fields) = frame.fields else {
        return true;
    };
    let Some(camera) = frame.camera else {
        return true;
    };
    let p = pose.position;
    let dist_sq = distance_sq(camera, p);
    let range = f64::from(frame.draw_range);
    if dist_sq >= range * range {
        return !ship && fields.fields.enclosure != 2 && nebula.is_none();
    }
    let Some(controller) = fields.fields.controller else {
        return true;
    };
    let e = if nebula == Some(controller) {
        depth
    } else {
        if f64::from(depth) > 0.25 {
            return false;
        }
        0.0
    };
    match fields.fields.enclosure {
        2 => e > 0.0,
        0 => e < 1.0,
        _ => e < 1.0 || near_key(dist_sq, planet_radius) <= fields.fields.radius_sq,
    }
}

/// `EnqueueObject`'s `DistSq` of an object within the draw range, which
/// its field rule, its near bucket and its place in the bucket read: the
/// squared distance as a float, less the squared radius of a planet or
/// moon (0 for anything else).
fn near_key(dist_sq: f64, planet_radius: f32) -> f32 {
    let r = f64::from(planet_radius);
    narrow_f32(f64::from(narrow_f32(dist_sq)) - r * r)
}

/// `EnqueueObject`'s near bucket for an object kept at the sort key `key`:
/// bucket 1 in the field controller's nebula, any other bucket 0; within
/// 200 of the camera by the key, bucket 1 with the camera in a field and 0
/// outside; a Veilborn object three buckets up.
fn near_pass(
    frame: &SceneFrame<'_>,
    (nebula, depth): (Option<usize>, f32),
    key: f32,
    veilborn: bool,
) -> neuron_client::engine::ModelPass {
    use neuron_client::engine::ModelPass;
    // The jump arm draws the player's ship without the buckets.
    let fields = frame.fields.filter(|_| !frame.jump_tunnel);
    let inside = fields.is_some_and(|f| {
        if key < 40000.0 {
            return f.fields.enclosure != 0;
        }
        f.fields
            .controller
            .is_some_and(|c| nebula == Some(c) && depth > 0.0)
    });
    match (inside, veilborn) {
        (false, false) => ModelPass::Near,
        (true, false) => ModelPass::Inside,
        (false, true) => ModelPass::NearVeilborn,
        (true, true) => ModelPass::InsideVeilborn,
    }
}

/// `EnqueueObject`'s squared distance: each difference rounded to a float,
/// the sum `y*y + z*z + x*x` kept unrounded for the range test.
fn distance_sq(camera: Vector, at: Vector) -> f64 {
    let d = |o: f32, c: f32| f64::from(narrow_f32(f64::from(o) - f64::from(c)));
    let (dz, dy, dx) = (d(at.z, camera.z), d(at.y, camera.y), d(at.x, camera.x));
    dy * dy + dz * dz + dx * dx
}

#[allow(clippy::cast_possible_truncation)]
fn narrow_f32(v: f64) -> f32 {
    v as f32
}

fn distance(a: Vector, b: Vector) -> f32 {
    let (x, y, z) = (
        f64::from(a.x) - f64::from(b.x),
        f64::from(a.y) - f64::from(b.y),
        f64::from(a.z) - f64::from(b.z),
    );
    #[allow(clippy::cast_possible_truncation)]
    let d = (x * x + y * y + z * z).sqrt() as f32;
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::{ClientObject, ObjectPose};
    use neuron_core::math::Matrix;

    /// The engine calls, recorded; files named "missing*" do not load.
    #[derive(Default)]
    struct Models {
        made: Vec<Vec<u8>>,
        live: BTreeMap<usize, Transform>,
        hidden: Vec<usize>,
        starspheres: Vec<usize>,
        destroyed: Vec<usize>,
        lighting: BTreeMap<usize, Option<ModelLighting>>,
        lod_ranges: Vec<(i32, i32, f32, f32)>,
        passes: BTreeMap<usize, (neuron_client::engine::ModelPass, f32)>,
        detached: Vec<(usize, u32)>,
        cloaks: Vec<(usize, Option<f32>, bool)>,
        envmaps: Vec<(usize, Option<Vec<u8>>)>,
        joints: BTreeMap<usize, Vec<Vec<f32>>>,
        lod_flags: Vec<(i32, u32)>,
        draws: BTreeMap<usize, (u32, Option<LodBind>)>,
        planes: Option<neuron_client::engine::ScenePlanes>,
        markers: BTreeMap<usize, neuron_client::engine::ModelMarker>,
        spheres: Vec<(usize, i32, f32)>,
    }

    impl SceneModels for Models {
        fn set_model_sphere_detail(&mut self, model: usize, max_level: i32, lod_scale: f32) {
            self.spheres.push((model, max_level, lod_scale));
        }
        fn set_model_marker(
            &mut self,
            model: usize,
            marker: Option<neuron_client::engine::ModelMarker>,
        ) {
            match marker {
                Some(m) => self.markers.insert(model, m),
                None => self.markers.remove(&model),
            };
        }
        fn set_scene_planes(&mut self, planes: Option<neuron_client::engine::ScenePlanes>) {
            self.planes = planes;
        }
        fn create_model(&mut self, path: &[u8]) -> Option<usize> {
            if path.starts_with(b"missing") || path.is_empty() {
                return None;
            }
            self.made.push(path.to_vec());
            let id = self.made.len() - 1;
            self.live.insert(id, Transform::IDENTITY);
            Some(id)
        }
        fn model_extent(&mut self, model: usize) -> (f32, Vector) {
            #[allow(clippy::cast_precision_loss)]
            let x = model as f32 + 0.5;
            (10.0, Vector { x, y: 0.0, z: 0.0 })
        }
        fn place_model(&mut self, model: usize, transform: &Transform) {
            self.live.insert(model, *transform);
        }
        fn set_model_visible(&mut self, model: usize, visible: bool) {
            self.hidden.retain(|&m| m != model);
            if !visible {
                self.hidden.push(model);
            }
        }
        fn destroy_model(&mut self, model: usize) {
            assert!(self.live.remove(&model).is_some(), "destroyed twice");
            self.destroyed.push(model);
        }
        fn set_model_cloak(&mut self, model: usize, opacity: Option<f32>, cloak_material: bool) {
            self.cloaks.push((model, opacity, cloak_material));
        }
        fn set_model_envmap(&mut self, model: usize, name: Option<&[u8]>) {
            self.envmaps.push((model, name.map(<[u8]>::to_vec)));
        }
        fn set_model_draw(&mut self, model: usize, flags: u32, bind: Option<LodBind>) {
            self.draws.insert(model, (flags, bind));
        }
        fn detach_part(&mut self, model: usize, part: u32) -> Option<usize> {
            if part == 0 || !self.live.contains_key(&model) {
                return None;
            }
            self.detached.push((model, part));
            self.made.push(format!("part {part:#x}").into_bytes());
            let id = self.made.len() - 1;
            self.live.insert(id, Transform::IDENTITY);
            Some(id)
        }
        fn set_starspheres(&mut self, models: &[usize]) {
            self.starspheres = models.to_vec();
        }
        fn set_model_joint_params(&mut self, model: usize, params: &[Vec<f32>]) {
            self.joints.insert(model, params.to_vec());
        }
        fn set_model_lighting(&mut self, model: usize, lighting: Option<ModelLighting>) {
            self.lighting.insert(model, lighting);
        }
        fn set_model_pass(
            &mut self,
            model: usize,
            pass: Option<(neuron_client::engine::ModelPass, f32)>,
        ) {
            match pass {
                Some(p) => self.passes.insert(model, p),
                None => self.passes.remove(&model),
            };
        }
        fn model_lod_parts(&mut self, model: usize) -> Vec<(Vec<u8>, i32, i32)> {
            #[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
            let handle = model as i32 + 100;
            vec![(b"Root".to_vec(), handle, 2)]
        }
        fn set_archetype_lod_range(
            &mut self,
            handle: i32,
            level: i32,
            near: f32,
            far: f32,
            flags: u32,
        ) {
            self.lod_ranges.push((handle, level, near, far));
            if !self.lod_flags.contains(&(handle, flags)) {
                self.lod_flags.push((handle, flags));
            }
        }
    }

    /// Poses and files by id.
    struct View(Vec<(u32, ObjectPose, &'static [u8])>);

    impl ObjectView for View {
        fn pose(&self, o: &ClientObject) -> Option<ObjectPose> {
            self.0
                .iter()
                .find(|(id, ..)| *id == o.id)
                .map(|(_, p, _)| *p)
        }
        fn model_file(&self, o: &ClientObject) -> Option<Vec<u8>> {
            self.0
                .iter()
                .find(|(id, ..)| *id == o.id)
                .map(|(.., f)| f.to_vec())
        }
    }

    fn pose(x: f32, radius: f32, type_bits: u32) -> ObjectPose {
        ObjectPose {
            position: Vector { x, y: 0.0, z: 0.0 },
            orientation: Matrix::IDENTITY,
            radius,
            type_bits: Some(type_bits),
            vibe: None,
        }
    }

    fn object(id: u32, kind: ClientObjectKind) -> ClientObject {
        ClientObject {
            id,
            kind,
            archetype: id,
            handle: None,
            remote_physics: false,
        }
    }

    const ALL: SceneOptions = SceneOptions {
        background: true,
        stars: true,
        objects: true,
        ships: true,
        projectiles: true,
        debris: true,
        solar: true,
        planets: true,
        sun: true,
    };

    fn frame<'a>(
        objects: &'a ClientObjects,
        view: &'a dyn ObjectView,
        options: SceneOptions,
    ) -> SceneFrame<'a> {
        SceneFrame {
            options,
            objects,
            view,
            player: None,
            first_person: false,
            camera: Some(Vector::ZERO),
            lighting: LightingOptions {
                lighting: false,
                ambient: 0,
                effects: false,
            },
            now: 0.0,
            draw_range: 20_000.0,
            fields: None,
            pieces: &[],
            pilots: None,
            jump_tunnel: false,
            tunnel_lighting: Default::default(),
            frustum: None,
        }
    }

    /// `EnqueueObject`'s near buckets: 1 for an object in the controller's
    /// nebula and, with the camera in a field, for one within 200; 0
    /// otherwise; three up for a Veilborn one; the jump arm keeps 0.
    #[test]
    fn the_near_buckets_follow_the_field_controller() {
        use crate::environment::fields::{FieldOptions, SpaceFields, SpaceNebula};
        use neuron_client::engine::ModelPass;
        let objects = ClientObjects::default();
        let view = View(Vec::new());
        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = Vector::new(1000.0, 1000.0, 1000.0);
        let mut fields = crate::space_effects::FieldFrame {
            replaced: Default::default(),
            overlay: None,
            nebulae: vec![SpaceNebula::new(zone, 100.0, 0.0)],
            fields: SpaceFields {
                controller: Some(0),
                enclosure: 0,
                radius_sq: 0.0,
            },
            options: FieldOptions {
                effects: true,
                nebula: true,
            },
            camera: Vector::ZERO,
            queue: Vec::new(),
        };
        let (inside, outside) = ((Some(0), 1.0), (None, 0.0));
        let far = 1e6;
        let bare = frame(&objects, &view, ALL);
        assert_eq!(near_pass(&bare, inside, far, false), ModelPass::Near);
        {
            let f = SceneFrame {
                fields: Some(&fields),
                ..frame(&objects, &view, ALL)
            };
            assert_eq!(near_pass(&f, inside, far, false), ModelPass::Inside);
            assert_eq!(near_pass(&f, inside, far, true), ModelPass::InsideVeilborn);
            assert_eq!(near_pass(&f, outside, far, false), ModelPass::Near);
            assert_eq!(near_pass(&f, outside, far, true), ModelPass::NearVeilborn);
            assert_eq!(near_pass(&f, inside, 100.0, false), ModelPass::Near);
        }
        fields.fields.enclosure = 1;
        let mut f = SceneFrame {
            fields: Some(&fields),
            ..frame(&objects, &view, ALL)
        };
        assert_eq!(near_pass(&f, outside, 100.0, false), ModelPass::Inside);
        assert_eq!(near_pass(&f, outside, far, false), ModelPass::Near);
        f.jump_tunnel = true;
        assert_eq!(near_pass(&f, inside, 100.0, false), ModelPass::Near);
    }

    /// PT276: the `level_of_detail` option moved in space reaches the
    /// models already there: the archetypes' switch distances again and the
    /// planets' spheres, which a planet made later does not take.
    #[test]
    fn a_moved_level_of_detail_reaches_what_is_in_view() {
        let mut objects = ClientObjects::default();
        let view = View(vec![
            (1, pose(100.0, 10.0, 0), b"ship.cmp"),
            (2, pose(3000.0, 10.0, 1), b"planet.sph"),
            (3, pose(300.0, 10.0, 0x100), b"station.cmp"),
            (4, pose(4000.0, 10.0, 1), b"moon.sph"),
        ]);
        objects.register(object(1, ClientObjectKind::Ship), &view);
        objects.register(object(2, ClientObjectKind::Solar), &view);
        objects.register(object(3, ClientObjectKind::Solar), &view);
        let mut scene = SpaceScene::default();
        let mut node = crate::arch_lod::LodNode::default();
        node.ranges[..4].copy_from_slice(&[0.0, 1000.0, 2000.0, -1.0]);
        scene.lods.archetypes.insert(
            1,
            crate::arch_lod::CliObjLod {
                nodes: vec![node],
                ..crate::arch_lod::CliObjLod::default()
            },
        );
        let mut models = Models::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        let made = std::mem::take(&mut models.lod_ranges);
        assert!(!made.is_empty());
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert!(models.lod_ranges.is_empty() && models.spheres.is_empty());

        scene.lod_globals = crate::arch_lod::LodContext::level_of_detail(0.3);
        scene.lod_globals_changed = true;
        objects.register(object(4, ClientObjectKind::Solar), &view);
        scene.update(&mut models, &frame(&objects, &view, ALL));
        // The low setting switches the finest level off (`MinSpecLOD` 1).
        assert_eq!(models.lod_ranges.len(), made.len());
        assert_eq!(made[0].3, 700.208);
        assert_eq!(models.lod_ranges[0], (made[0].0, 0, 0.0, 0.0));
        let planet = models.made.iter().position(|f| f == b"planet.sph").unwrap();
        assert_eq!(models.spheres, [(planet, 8, 2.0)]);
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(models.spheres.len(), 1, "once");
        // The slider's range, from its lowest setting's scale of 0.5 up.
        assert_eq!(sphere_detail(0.5), (7, 3.0));
        assert_eq!(sphere_detail(0.75), (8, 2.0));
        assert_eq!(sphere_detail(1.0), (10, 1.0));
        assert_eq!(sphere_detail(2.0), (10, 1.0));
    }

    /// PT277: a waypoint solar is drawn as the HUD's marker, at any
    /// distance the draw keeps, and only for the HUD's active waypoint with
    /// the cursor drawn.
    #[test]
    fn a_waypoint_draws_the_huds_marker() {
        use neuron_client::engine::{ModelMarker, ModelPass};
        let mut objects = ClientObjects::default();
        let turned = Matrix {
            m: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        };
        let mark = WaypointMark {
            object: 7,
            orientation: turned,
            active: true,
            fade: 1.0,
            cursor_drawn: true,
            outline: true,
        };
        let run = |objects: &ClientObjects, x: f32, options, mark: Option<WaypointMark>| {
            let view = View(vec![
                (1, pose(0.0, 10.0, 0), b"ship.cmp"),
                (7, pose(x, 10.0, 0x200), b"nav.3db"),
            ]);
            let mut scene = SpaceScene {
                record: true,
                waypoint: mark,
                ..SpaceScene::default()
            };
            let mut models = Models::default();
            let player = objects.find(1, 1).map(|(key, _)| key);
            scene.update(
                &mut models,
                &SceneFrame {
                    player,
                    ..frame(objects, &view, options)
                },
            );
            let noted = scene.notes.iter().any(|n| n.id == 7);
            let model = models.made.iter().position(|f| f == b"nav.3db").unwrap();
            let shown = !models.hidden.contains(&model);
            assert_eq!(shown, models.markers.contains_key(&model));
            assert!(
                !models.lighting.contains_key(&model),
                "no lights of its own"
            );
            (noted, models.markers.get(&model).copied(), models, model)
        };
        let view = View(Vec::new());
        objects.register(object(1, ClientObjectKind::Ship), &view);
        objects.register(object(7, ClientObjectKind::Solar), &view);

        let (noted, marker, models, model) = run(&objects, 2500.0, ALL, Some(mark));
        assert!(noted);
        let near = ModelMarker {
            color: [0xce, 0x5a, 0xff, 0xff],
            outline: Some([0xff, 0x80, 0xff, 0xff]),
            size: 1.0,
        };
        assert_eq!(marker, Some(near));
        assert_eq!(models.live[&model].rotation, turned, "the spin at the draw");
        assert_eq!(models.passes[&model], (ModelPass::Near, 2500.0 * 2500.0));
        // Out of the spatial query's reach, growing with the distance.
        let (_, marker, ..) = run(&objects, 16_000.0, ALL, Some(mark));
        assert_eq!(marker.unwrap().size, 8.0);
        let (_, marker, models, model) = run(&objects, 1_000_000.0, ALL, Some(mark));
        assert_eq!(marker.unwrap().size, 99.0);
        assert_eq!(models.passes[&model].0, ModelPass::Far);
        // Near it the marker fades; without the option it has no outline.
        let faded = WaypointMark {
            fade: 0.5,
            outline: false,
            ..mark
        };
        let (_, marker, ..) = run(&objects, 50.0, ALL, Some(faded));
        assert_eq!(
            marker,
            Some(ModelMarker {
                color: [0xce, 0x5a, 0xff, 127],
                outline: None,
                size: 1.0,
            })
        );
        // Walked but not drawn: not active, or the cursor away.
        for hidden in [
            WaypointMark {
                active: false,
                ..mark
            },
            WaypointMark {
                cursor_drawn: false,
                ..mark
            },
        ] {
            let (noted, marker, ..) = run(&objects, 100.0, ALL, Some(hidden));
            assert!(noted && marker.is_none());
        }
        // Another waypoint solar than the HUD's, or solars off: not walked.
        let other = WaypointMark { object: 8, ..mark };
        let no_solars = SceneOptions {
            solar: false,
            ..ALL
        };
        for (options, mark) in [(ALL, None), (ALL, Some(other)), (no_solars, Some(mark))] {
            let (noted, marker, ..) = run(&objects, 100.0, options, mark);
            assert!(!noted && marker.is_none());
        }
    }

    /// PT244: with the camera in a nebula's edge fog, an object fully in the
    /// nebula is kept within the fog's reach by its squared distance, less a
    /// planet's squared radius.
    #[test]
    fn a_planet_shows_through_the_edge_fog_by_its_radius() {
        use crate::environment::fields::{FieldOptions, SpaceFields, SpaceNebula};
        let objects = ClientObjects::default();
        let view = View(Vec::new());
        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = Vector::new(50_000.0, 50_000.0, 50_000.0);
        let fields = crate::space_effects::FieldFrame {
            replaced: Default::default(),
            overlay: None,
            nebulae: vec![SpaceNebula::new(zone, 100.0, 0.0)],
            fields: SpaceFields {
                controller: Some(0),
                enclosure: 1,
                radius_sq: 6000.0 * 6000.0,
            },
            options: FieldOptions {
                effects: true,
                nebula: true,
            },
            camera: Vector::ZERO,
            queue: Vec::new(),
        };
        let f = SceneFrame {
            fields: Some(&fields),
            ..frame(&objects, &view, ALL)
        };
        let keeps = |x, radius| field_keeps(&f, &pose(x, 1500.0, 1), (Some(0), 1.0), false, radius);
        assert!(keeps(5990.0, 0.0) && !keeps(6010.0, 0.0));
        // The root of 6000 squared plus 1500 squared is 6184.7.
        assert!(keeps(6180.0, 1500.0) && !keeps(6190.0, 1500.0));

        // The scene asks so for a planet, and for a station without it.
        let view = View(vec![
            (1, pose(6100.0, 1500.0, 1), b"solar/planet.sph"),
            (2, pose(-6100.0, 1500.0, 0x100), b"solar/station.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        let planet = objects.register(object(1, ClientObjectKind::Solar), &view);
        let station = objects.register(object(2, ClientObjectKind::Solar), &view);
        let f = SceneFrame {
            fields: Some(&fields),
            ..frame(&objects, &view, ALL)
        };
        let mut scene = SpaceScene::default();
        scene.update(&mut Models::default(), &f);
        assert!(scene.object_drawn(planet) && !scene.object_drawn(station));
    }

    /// `SpaceObjDrawPass`'s far plane: the draw range plus 1000, or fully
    /// inside a field the controller's `FogFarClamp` when that is smaller
    /// (the far plane the LOD picks classify against and the near pass
    /// draws with).
    #[test]
    fn a_fields_core_clamps_the_walks_far_plane() {
        use crate::environment::fields::{FieldOptions, SpaceFields, SpaceNebula};
        let objects = ClientObjects::default();
        let view = View(Vec::new());
        let mut f = frame(&objects, &view, ALL);
        assert_eq!(pass_far_plane(&f), 21_000.0);
        let mut nebula = SpaceNebula::new(game_sim::data::zone::Zone::new(0), 100.0, 0.0);
        nebula.fog_far = 3000.0;
        let mut fields = crate::space_effects::FieldFrame {
            replaced: Default::default(),
            overlay: None,
            nebulae: vec![nebula],
            fields: SpaceFields {
                controller: Some(0),
                enclosure: 1,
                radius_sq: 0.0,
            },
            options: FieldOptions {
                effects: true,
                nebula: true,
            },
            camera: Vector::ZERO,
            queue: Vec::new(),
        };
        f.fields = Some(&fields);
        assert_eq!(pass_far_plane(&f), 21_000.0, "partly inside: no clamp");
        fields.fields.enclosure = 2;
        let f = SceneFrame {
            fields: Some(&fields),
            ..frame(&objects, &view, ALL)
        };
        assert_eq!(pass_far_plane(&f), 5000.0, "the 5000 floor");
        for (wanted, plane) in [(9000.0, 9000.0), (1.0e6, 21_000.0), (10.0, 5000.0)] {
            let mut volume = fields.clone();
            volume.replaced.far_plane = Some(wanted);
            let f = SceneFrame {
                fields: Some(&volume),
                ..frame(&objects, &view, ALL)
            };
            assert_eq!(pass_far_plane(&f), plane, "a volumetric nebula");
        }
        let mut models = Models::default();
        SpaceScene::default().update(
            &mut models,
            &SceneFrame {
                camera: Some(Vector::ZERO),
                ..f
            },
        );
        let planes = models.planes.expect("the scene's planes");
        assert_eq!((planes.far_pass, planes.near_pass), (250_000.0, 5000.0));
        fields.nebulae[0].fog_far = 30_000.0;
        let f = SceneFrame {
            fields: Some(&fields),
            ..frame(&objects, &view, ALL)
        };
        assert_eq!(pass_far_plane(&f), 21_000.0, "never past the draw far");
    }

    #[test]
    fn the_star_sphere_loads_the_layers_its_quality_wants() {
        let mut scene = SpaceScene::default();
        scene.set_background(Some(&Background {
            basic_stars: b"basic.cmp".to_vec(),
            complex_stars: b"complex.cmp".to_vec(),
            nebulae: b"nebulae.cmp".to_vec(),
        }));
        let (objects, view) = (ClientObjects::default(), View(Vec::new()));
        let mut models = Models::default();

        // Quality 3 as constructed: nebulae, then complex stars; drawn
        // complex stars first, nebulae last.
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(
            models.made,
            [b"nebulae.cmp".to_vec(), b"complex.cmp".to_vec()]
        );
        assert_eq!(models.starspheres, [1, 0]);
        // Each placed at its own extent's centre.
        assert!((models.live[&1].translation.x - 1.5).abs() < f32::EPSILON);

        // 0.6: quality 2, the complex stars released for the basic ones.
        scene.apply_detail(0.6);
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(models.destroyed, [1]);
        assert_eq!(
            models.made.last().map(Vec::as_slice),
            Some(&b"basic.cmp"[..])
        );
        assert_eq!(models.starspheres, [2, 0]);

        // STARS off: nothing drawn, nothing released.
        let off = SceneOptions {
            stars: false,
            ..ALL
        };
        scene.update(&mut models, &frame(&objects, &view, off));
        assert!(models.starspheres.is_empty());
        assert_eq!(models.live.len(), 2);

        scene.release(&mut models);
        assert!(models.live.is_empty());
    }

    /// `StarSysLeave` then the next system's `StarSysLoadIni`: the old
    /// layers are released at the next update and the new system's loaded.
    #[test]
    fn leaving_the_system_loads_the_next_systems_star_sphere() {
        let mut scene = SpaceScene::default();
        scene.set_background(Some(&Background {
            basic_stars: b"basic.cmp".to_vec(),
            complex_stars: b"complex.cmp".to_vec(),
            nebulae: b"nebulae.cmp".to_vec(),
        }));
        let (objects, view) = (ClientObjects::default(), View(Vec::new()));
        let mut models = Models::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(models.live.len(), 2);

        scene.leave_system();
        assert!(!scene.background_read(), "the next system's is read");
        scene.set_background(Some(&Background {
            basic_stars: b"basic2.cmp".to_vec(),
            complex_stars: b"complex2.cmp".to_vec(),
            nebulae: b"nebulae2.cmp".to_vec(),
        }));
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(models.destroyed.len(), 2, "the left system's layers");
        assert_eq!(
            &models.made[2..],
            [b"nebulae2.cmp".to_vec(), b"complex2.cmp".to_vec()]
        );
        assert_eq!(models.live.len(), 2);
    }

    /// PT248: a system without a `[Background]` section keeps the layer
    /// names of the last one that had it, through a jump and into the next
    /// space state; with no section read yet there is nothing to show. From
    /// a nebula's core, where these systems keep the camera, none is drawn.
    #[test]
    fn a_system_without_a_background_shows_the_last_ones_stars() {
        use crate::environment::fields::{FieldOptions, SpaceFields, SpaceNebula};
        let (objects, view) = (ClientObjects::default(), View(Vec::new()));
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        scene.set_system(None, b"");
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert!(models.made.is_empty(), "no section read yet");
        scene.release(&mut models);

        let names = Background {
            basic_stars: b"basic.cmp".to_vec(),
            complex_stars: b"complex.cmp".to_vec(),
            nebulae: b"nebulae.cmp".to_vec(),
        };
        let layers = [b"nebulae.cmp".to_vec(), b"complex.cmp".to_vec()];
        scene.leave_system();
        scene.set_background(Some(&names));
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(models.made, layers);

        // The jump: released, then loaded again under the same names, once
        // the camera is out of the nebula's core.
        scene.leave_system();
        scene.set_system(None, b"");
        let within = |enclosure| crate::space_effects::FieldFrame {
            replaced: Default::default(),
            overlay: None,
            nebulae: vec![SpaceNebula::new(
                game_sim::data::zone::Zone::new(0),
                100.0,
                0.0,
            )],
            fields: SpaceFields {
                controller: Some(0),
                enclosure,
                radius_sq: 0.0,
            },
            options: FieldOptions {
                effects: true,
                nebula: true,
            },
            camera: Vector::ZERO,
            queue: Vec::new(),
        };
        let (core, edge) = (within(2), within(1));
        let mut f = SceneFrame {
            fields: Some(&core),
            ..frame(&objects, &view, ALL)
        };
        scene.update(&mut models, &f);
        assert_eq!((models.live.len(), models.made.len()), (0, 2));
        assert!(models.starspheres.is_empty(), "none from the core");
        f.fields = Some(&edge);
        scene.update(&mut models, &f);
        assert_eq!(models.made[2..], layers);
        assert_eq!(models.starspheres.len(), 2);

        // The next space state takes the names the last one left.
        let mut next = SpaceScene::default();
        next.set_layer_names(&scene.layer_names());
        next.set_system(None, b"");
        next.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(models.made[4..], layers);
    }

    /// A ship's mounted items (D1418, PT5): each attached item with a root
    /// instance in the world's scene gets its archetype's model, posed at
    /// the instance's world transform with the world's joints below it (a
    /// turret's aim), hidden with its owner and destroyed when the item or
    /// the owner goes.
    #[test]
    fn a_ships_mounted_items_are_drawn_with_it() {
        use crate::objects::EquipmentModel;
        use neuron_core::scene::InstanceId;
        use std::cell::RefCell;

        struct Mounted {
            base: View,
            items: RefCell<Vec<EquipmentModel>>,
        }
        impl ObjectView for Mounted {
            fn pose(&self, o: &ClientObject) -> Option<ObjectPose> {
                self.base.pose(o)
            }
            fn model_file(&self, o: &ClientObject) -> Option<Vec<u8>> {
                self.base.model_file(o)
            }
            fn equipment_models(&self, o: &ClientObject) -> Vec<EquipmentModel> {
                if o.id == 1 {
                    self.items.borrow().clone()
                } else {
                    Vec::new()
                }
            }
            fn instance_transform(&self, instance: InstanceId) -> Option<Transform> {
                let mut t = Transform::IDENTITY;
                #[allow(clippy::cast_precision_loss)]
                let x = instance.index() as f32;
                t.translation = Vector { x, y: 5.0, z: 0.0 };
                Some(t)
            }
            fn instance_joint_params(&self, _: InstanceId) -> Vec<Vec<f32>> {
                vec![Vec::new(), vec![0.25]]
            }
        }
        let item = |id: u16, instance: u32, file: &[u8]| EquipmentModel {
            id,
            archetype: u32::from(id) + 1000,
            instance: InstanceId::from_index(instance),
            file: file.to_vec(),
            materials: Vec::new(),
        };
        let view = Mounted {
            base: View(vec![(1, pose(100.0, 20.0, 1), b"ships/transport.cmp")]),
            items: RefCell::new(vec![
                item(3, 7, b"equipment/turret.cmp"),
                item(4, 9, b"equipment/pod.3db"),
            ]),
        };
        let mut objects = ClientObjects::default();
        let ship = objects.register(object(1, ClientObjectKind::Ship), &view);
        let mut scene = SpaceScene::default();
        // The pod's archetype (1004) has LOD ranges: its model's parts take
        // them, with the root selection of a non-solar, non-ship (0).
        let mut reader = neuron_core::ini::IniReader::new();
        let text = b"[CargoPod]\nnickname = pod\nLODranges = 0, 1500\n".to_vec();
        assert!(reader.open(b"select_equip.ini", text));
        let mut db = crate::arch_lod::ArchLodDb::default();
        db.read(&mut reader);
        let lod = db.archetypes.values().next().cloned().expect("lod");
        scene.lods.archetypes.insert(1004, lod);
        let mut models = Models::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(
            models.lod_flags,
            [(102, 0)],
            "the pod's model (2), handle 102, flag 0"
        );
        assert_eq!(
            models.made,
            [
                b"ships/transport.cmp".to_vec(),
                b"equipment/turret.cmp".to_vec(),
                b"equipment/pod.3db".to_vec(),
            ]
        );
        // Each item at its instance's world transform, with its joints,
        // its owner's pass and lights.
        assert!((models.live[&1].translation.x - 7.0).abs() < f32::EPSILON);
        assert!((models.live[&2].translation.x - 9.0).abs() < f32::EPSILON);
        assert_eq!(models.joints[&1], [Vec::new(), vec![0.25]]);
        assert_eq!(models.passes.get(&1), models.passes.get(&0));
        assert!(models.lighting.contains_key(&2));
        // Its owner's flags too (PT120): by the switch distances, and on
        // the player's ship at the low setting the second level, as
        // instances below the ship's root; above it the first.
        assert_eq!(models.draws[&0], (DRAW_PICK_SWITCH, None));
        assert_eq!(models.draws[&1], (DRAW_PICK_SWITCH, None));
        let mut f = frame(&objects, &view, ALL);
        f.player = Some(ship);
        scene.lod_globals = (true, 0.5);
        scene.update(&mut models, &f);
        assert_eq!(
            models.draws[&0],
            (DRAW_KEEP_CURRENT, Some(LodBind::Root(1)))
        );
        for item in [1, 2] {
            assert_eq!(
                models.draws[&item],
                (DRAW_KEEP_CURRENT, Some(LodBind::Child(1)))
            );
        }
        scene.lod_globals = (false, 2.0);
        scene.update(&mut models, &f);
        assert_eq!(models.draws[&1], (0, None));

        // The pod goes (destroyed or separated): its model with it.
        view.items.borrow_mut().pop();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(models.destroyed, [2]);

        // SHIPS off: the ship and its turret are hidden together.
        let off = SceneOptions {
            ships: false,
            ..ALL
        };
        scene.update(&mut models, &frame(&objects, &view, off));
        assert!(models.hidden.contains(&0) && models.hidden.contains(&1));

        // Out of the view the two are hidden together (PT295), and they are
        // back in the first frame that has the ship in it. The view turns
        // half around, so the ship 100 to the right goes out and in.
        use neuron_client::ui::camera::Camera;
        use neuron_client::ui::widescreen::Surface;
        let mut camera = Camera::new(Surface::new(1024, 768));
        let ahead = camera.view_transform();
        let side = |right: f32, back: f32| {
            let m = [[0.0, 0.0, right], [0.0, 1.0, 0.0], [back, 0.0, 0.0]];
            Transform::new(Matrix { m }, ahead.translation)
        };
        let (towards, away) = (side(1.0, -1.0), side(-1.0, 1.0));
        for (view_at, seen) in [
            (away, false),
            (towards, true),
            (away, false),
            (towards, true),
        ] {
            let mut f = frame(&objects, &view, ALL);
            f.frustum = Some((view_at, &camera));
            scene.update(&mut models, &f);
            for m in [0, 1] {
                assert_eq!(models.hidden.contains(&m), !seen, "model {m}");
            }
            assert_eq!(scene.object_swept(ship), seen);
        }

        // The ship goes: its items' models with it.
        objects.unregister(ship);
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert!(models.live.is_empty(), "{:?}", models.live);
    }

    #[test]
    fn a_solar_is_large_by_its_object_radius() {
        // 20000 away: a solar of radius 0 is beyond the spatial range, one
        // of radius 300 was filed as a large solar and is drawn from anywhere.
        let view = View(vec![
            (1, pose(20_000.0, 0.0, 4), b"solar/station.cmp"),
            (2, pose(20_000.0, 300.0, 4), b"solar/sun.sph"),
        ]);
        let mut objects = ClientObjects::default();
        let station = objects.register(object(1, ClientObjectKind::Solar), &view);
        let sun = objects.register(object(2, ClientObjectKind::Solar), &view);
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert!(!scene.object_drawn(station));
        assert!(scene.object_drawn(sun));
    }

    #[test]
    fn an_object_beyond_its_lod_ranges_is_not_drawn() {
        let view = View(vec![
            (1, pose(1000.0, 20.0, 0), b"ships/near.cmp"),
            (2, pose(5000.0, 20.0, 0), b"ships/far.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        let near = objects.register(object(1, ClientObjectKind::Ship), &view);
        let far = objects.register(object(2, ClientObjectKind::Ship), &view);
        let mut scene = SpaceScene::default();
        // Both archetypes (the fake's ids are the object ids) end at 3000.
        let mut reader = neuron_core::ini::IniReader::new();
        let text = b"[Ship]\nnickname = a\nLODranges = 0, 1500, 3000\n".to_vec();
        assert!(reader.open(b"shiparch.ini", text));
        let mut db = crate::arch_lod::ArchLodDb::default();
        db.read(&mut reader);
        let lod = db.archetypes.values().next().cloned().expect("lod");
        scene.lods.archetypes.insert(1, lod.clone());
        scene.lods.archetypes.insert(2, lod);
        let mut models = Models::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert!(scene.object_drawn(near));
        assert!(!scene.object_drawn(far), "5000 is past the last range");
        // Each model's two levels got their scaled switch distances.
        assert_eq!(models.lod_ranges.len(), 4);
        assert_eq!(models.lod_ranges[0].1, 0);
        assert!((models.lod_ranges[1].3 - 2100.62).abs() < 0.01);
    }

    #[test]
    fn past_the_draw_range_only_solars_are_drawn() {
        let view = View(vec![
            (1, pose(25_000.0, 20.0, 0), b"ships/far.cmp"),
            (2, pose(25_000.0, 300.0, 4), b"solar/planet.sph"),
        ]);
        let mut objects = ClientObjects::default();
        let ship = objects.register(object(1, ClientObjectKind::Ship), &view);
        let planet = objects.register(object(2, ClientObjectKind::Solar), &view);
        let mut scene = SpaceScene::default();
        let mut models = Models::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert!(
            !scene.object_drawn(ship),
            "25000 is past the 20000 draw range"
        );
        assert!(scene.object_drawn(planet), "a large solar is still drawn");
        // In the far pass, keyed by its squared distance.
        let model = scene.object_model(planet).expect("planet model");
        assert_eq!(
            models.passes.get(&model),
            Some(&(neuron_client::engine::ModelPass::Far, 625_000_000.0))
        );
    }

    #[test]
    fn from_inside_a_nebula_only_what_is_in_it_is_drawn() {
        use crate::environment::fields::{FieldOptions, SpaceNebula, select_field_controllers};
        use game_sim::data::zone::{Zone, ZoneShape};
        let mut zone = Zone::new(0);
        zone.shape = ZoneShape::Sphere;
        zone.size = Vector {
            x: 3000.0,
            y: 3000.0,
            z: 3000.0,
        };
        let mut nebula = SpaceNebula::new(zone, 100.0, 0.0);
        nebula.fog_far = 50.0;
        let nebulae = vec![nebula];
        let options = FieldOptions {
            effects: true,
            nebula: true,
        };
        let (fields, _) = select_field_controllers(&nebulae, options, [0.0; 3], 20_000.0);
        assert_eq!(fields.enclosure, 2, "the camera is in the core");
        let field_frame = crate::space_effects::FieldFrame {
            replaced: Default::default(),
            overlay: None,
            queue: Vec::new(),
            nebulae,
            fields,
            options,
            camera: Vector::ZERO,
        };
        let view = View(vec![
            (1, pose(1000.0, 20.0, 0), b"ships/in.cmp"),
            (2, pose(8000.0, 20.0, 0), b"ships/out.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        let inside = objects.register(object(1, ClientObjectKind::Ship), &view);
        let outside = objects.register(object(2, ClientObjectKind::Ship), &view);
        objects.update_nebulae(&view, &field_frame.nebulae, options, None, &|_| false, 1.5);
        let mut scene = SpaceScene::default();
        scene.set_background(Some(&Background {
            nebulae: b"nebulae.cmp".to_vec(),
            ..Background::default()
        }));
        let mut models = Models::default();
        let mut f = frame(&objects, &view, ALL);
        f.fields = Some(&field_frame);
        scene.update(&mut models, &f);
        assert!(scene.object_drawn(inside));
        assert!(!scene.object_drawn(outside), "outside the core");
        assert!(
            models.starspheres.is_empty(),
            "no star sphere from the core"
        );
    }

    /// PT47: `GameobjSubmitDraw`'s `RenderInstance` flags. Every object
    /// but the player's ship picks its level by the switch distances (8);
    /// the player's ship, at the low setting's scale (0.75 and below), is
    /// bound to its second level and kept (0x80), above it drawn at its
    /// first (0).
    #[test]
    fn only_the_players_ship_skips_the_switch_distances() {
        let view = View(vec![
            (1, pose(100.0, 20.0, 0), b"ships/other.cmp"),
            (2, pose(200.0, 20.0, 0), b"ships/player.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        let other = objects.register(object(1, ClientObjectKind::Ship), &view);
        let player = objects.register(object(2, ClientObjectKind::Ship), &view);
        let mut scene = SpaceScene::default();
        let mut models = Models::default();
        let mut f = frame(&objects, &view, ALL);
        f.player = Some(player);
        scene.lod_globals = (true, 0.5);
        scene.update(&mut models, &f);
        let (o, p) = (
            scene.object_model(other).expect("other model"),
            scene.object_model(player).expect("player model"),
        );
        assert_eq!(models.draws[&o], (DRAW_PICK_SWITCH, None));
        assert_eq!(
            models.draws[&p],
            (DRAW_KEEP_CURRENT, Some(LodBind::Root(1)))
        );
        scene.lod_globals = (false, 2.0);
        scene.update(&mut models, &f);
        assert_eq!(models.draws[&o], (DRAW_PICK_SWITCH, None));
        assert_eq!(models.draws[&p], (0, None));
    }

    /// D1425: `SpaceObjDrawPass`'s jump arm. With the player's jump in the
    /// tunnel only the player's ship is drawn: no other ship, no star
    /// sphere. Out of the tunnel the scene comes back.
    #[test]
    fn the_jump_tunnel_draws_the_players_ship_alone() {
        let view = View(vec![
            (1, pose(100.0, 20.0, 0), b"ships/other.cmp"),
            (2, pose(200.0, 20.0, 0), b"ships/player.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        let other = objects.register(object(1, ClientObjectKind::Ship), &view);
        let player = objects.register(object(2, ClientObjectKind::Ship), &view);
        let mut scene = SpaceScene::default();
        scene.set_background(Some(&Background {
            nebulae: b"nebulae.cmp".to_vec(),
            ..Background::default()
        }));
        let mut models = Models::default();
        let mut f = frame(&objects, &view, ALL);
        f.player = Some(player);
        f.jump_tunnel = true;
        f.lighting.lighting = true;
        f.tunnel_lighting = crate::scene_lights::TunnelLighting {
            ambient: Some([10, 20, 30]),
            light: Some(([0.0, -1.0, 0.0], [102, 102, 128])),
        };
        scene.update(&mut models, &f);
        assert!(
            models.lighting.values().flatten().any(|l| {
                l.lights.len() == 1
                    && l.ambient == neuron_client::engine::light::ambient_bytes([10, 20, 30])
            }),
            "the ship lit by the tunnel: {:?}",
            models.lighting
        );
        assert!(scene.object_drawn(player), "the player's ship");
        assert!(!scene.object_drawn(other), "no other ship");
        assert!(models.starspheres.is_empty(), "no star sphere");
        // Its own draw sweeps its effect list (`GameobjSubmitDraw` from the
        // ship's `Slot188`), so the arm's walk finds its engine fire.
        assert_eq!(scene.effect_swept, vec![player]);
        // From the cockpit the ship's own draw answers nothing (PT154).
        f.first_person = true;
        scene.update(&mut models, &f);
        assert!(!scene.object_drawn(player), "no hull around the cockpit");
        assert!(scene.effect_swept.is_empty(), "and no sweep");
        f.first_person = false;
        f.jump_tunnel = false;
        scene.update(&mut models, &f);
        assert!(
            models
                .lighting
                .values()
                .flatten()
                .all(|l| l.lights.is_empty()),
            "out of the tunnel its light is gone"
        );
        assert!(scene.object_drawn(other));
        assert!(!models.starspheres.is_empty());
    }

    #[test]
    fn a_missing_layer_is_reported_once() {
        let mut scene = SpaceScene::default();
        scene.set_background(Some(&Background {
            nebulae: b"missing.cmp".to_vec(),
            ..Background::default()
        }));
        let (objects, view) = (ClientObjects::default(), View(Vec::new()));
        let mut models = Models::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(scene.missing, [b"missing.cmp".to_vec()]);
        assert!(models.starspheres.is_empty());
    }

    /// The `spaceobj` records are the objects `SpaceObjDrawPass` hands
    /// `EnqueueObject`: a small solar only from the spatial fill around the
    /// camera, a large solar and a ship always; none in the jump arm.
    #[test]
    fn the_records_are_the_objects_the_walk_looks_at() {
        let view = View(vec![
            (1, pose(100.0, 20.0, 0), b"ships/a.cmp"),
            (2, pose(9_000.0, 50.0, 0), b"solar/near_station.cmp"),
            (3, pose(50_000.0, 50.0, 0), b"solar/far_station.cmp"),
            (4, pose(80_000.0, 5000.0, 1), b"solar/planet.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        objects.register(object(1, ClientObjectKind::Ship), &view);
        objects.register(object(2, ClientObjectKind::Solar), &view);
        objects.register(object(3, ClientObjectKind::Solar), &view);
        let planet = objects.register(object(4, ClientObjectKind::Solar), &view);
        assert!(objects.is_large_solar(planet));
        let mut scene = SpaceScene {
            record: true,
            ..SpaceScene::default()
        };
        let mut models = Models::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        let mut ids: Vec<u32> = scene.notes.iter().map(|n| n.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 4], "the far small solar is not looked at");
        let mut f = frame(&objects, &view, ALL);
        f.jump_tunnel = true;
        scene.update(&mut models, &f);
        assert!(scene.notes.is_empty(), "the jump arm walks nothing");
        assert!(scene.jump_arm);
    }

    #[test]
    fn ships_and_solars_get_models_posed_from_the_world() {
        let view = View(vec![
            (1, pose(100.0, 20.0, 0), b"ships/a.cmp"),
            (2, pose(200.0, 20.0, 0), b"ships/player.cmp"),
            (3, pose(50_000.0, 50.0, 0), b"solar/far_station.cmp"),
            (4, pose(80_000.0, 5000.0, 1), b"solar/planet.cmp"),
            (5, pose(300.0, 1.0, 0), b"missing/loot.cmp"),
            (6, pose(400.0, 20.0, 0), b"missing/ship.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        let ship = objects.register(object(1, ClientObjectKind::Ship), &view);
        let player = objects.register(object(2, ClientObjectKind::Ship), &view);
        let far = objects.register(object(3, ClientObjectKind::Solar), &view);
        let planet = objects.register(object(4, ClientObjectKind::Solar), &view);
        objects.register(object(5, ClientObjectKind::Loot), &view);
        let broken = objects.register(object(6, ClientObjectKind::Ship), &view);
        assert!(objects.is_large_solar(planet));
        let mut scene = SpaceScene::default();
        let mut models = Models::default();

        let mut f = frame(&objects, &view, ALL);
        f.player = Some(player);
        scene.update(&mut models, &f);
        // Every ship and solar has its model (the ship without one is
        // reported once); the small solar beyond the spatial range is
        // hidden; the loot's model file is missing too (D1432: loot is
        // drawn as debris is).
        assert_eq!(
            models.made,
            [
                b"ships/a.cmp".to_vec(),
                b"ships/player.cmp".to_vec(),
                b"solar/far_station.cmp".to_vec(),
                b"solar/planet.cmp".to_vec()
            ]
        );
        let far_model = scene.object_model(far).expect("far solar model");
        assert_eq!(models.hidden, [far_model]);
        assert_eq!(scene.object_model(broken), None);
        assert_eq!(
            scene.missing,
            [b"missing/ship.cmp".to_vec(), b"missing/loot.cmp".to_vec()]
        );
        // Lit with LIGHTING off in the test frame: a white ambient.
        assert_eq!(
            models
                .lighting
                .get(&0)
                .cloned()
                .flatten()
                .map(|l| l.ambient),
            Some(0xffff_ffff)
        );
        let a = scene.object_model(ship).expect("ship model");
        assert!((models.live[&a].translation.x - 100.0).abs() < f32::EPSILON);

        // From the cockpit the player's own ship is hidden; with PLANETS
        // off, the planet (type bit 0).
        f.first_person = true;
        f.options.planets = false;
        scene.update(&mut models, &f);
        let own = scene.object_model(player).expect("player model");
        let world = scene.object_model(planet).expect("planet model");
        assert_eq!(models.hidden, [far_model, own, world]);
        assert_eq!(models.made.len(), 4, "nothing made again");

        // An object that goes takes its model with it.
        objects.unregister(ship);
        let f = frame(&objects, &view, ALL);
        scene.update(&mut models, &f);
        assert_eq!(models.destroyed, [a]);
        assert_eq!(models.hidden, [far_model]);

        scene.release(&mut models);
        assert!(models.live.is_empty());
    }

    /// D1438: debris (kind 10) is drawn as a ship is, behind "DEBRIS". A
    /// piece split off an object draws the part it took from the owner's
    /// model, posed from the world, and keeps it after the owner's model
    /// goes; other debris loads its archetype's model.
    #[test]
    fn missiles_mines_and_counter_measures_are_drawn_behind_projectiles() {
        let view = View(vec![
            (1, pose(100.0, 2.0, 0), b"munitions/missile.cmp"),
            (2, pose(150.0, 2.0, 0), b"munitions/mine.cmp"),
            (3, pose(200.0, 2.0, 0), b"munitions/cm.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        let keys = [
            objects.register(object(1, ClientObjectKind::Guided), &view),
            objects.register(object(2, ClientObjectKind::Mine), &view),
            objects.register(object(3, ClientObjectKind::CounterMeasure), &view),
        ];
        let mut scene = SpaceScene::default();
        let mut models = Models::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert_eq!(models.made.len(), 3);
        assert!(keys.iter().all(|&k| scene.object_drawn(k)));
        // PROJECTILES off: their models stay, hidden.
        let off = SceneOptions {
            projectiles: false,
            ..ALL
        };
        scene.update(&mut models, &frame(&objects, &view, off));
        assert!(keys.iter().all(|&k| !scene.object_drawn(k)));
        assert_eq!(models.made.len(), 3, "nothing made again");
        scene.release(&mut models);
    }

    #[test]
    fn debris_draws_its_part_of_the_owners_model() {
        use game_sim::object::ObjHandle;
        let view = View(vec![
            (1, pose(100.0, 50.0, 0), b"station.cmp"),
            (2, pose(140.0, 5.0, 0), b""),
            (3, pose(160.0, 2.0, 0), b"innards.cmp"),
        ]);
        let mut objects = ClientObjects::default();
        let owner_handle = ObjHandle::from_key(7);
        let station = objects.register(
            ClientObject {
                handle: Some(owner_handle),
                ..object(1, ClientObjectKind::Solar)
            },
            &view,
        );
        let piece = objects.register(object(2, ClientObjectKind::Object), &view);
        let innards = objects.register(object(3, ClientObjectKind::Object), &view);
        let pieces = [(piece, owner_handle, 0x42)];
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        let mut f = frame(&objects, &view, ALL);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        let owner_model = scene.object_model(station).expect("the station");
        assert_eq!(models.detached, [(owner_model, 0x42)]);
        let piece_model = scene.object_model(piece).expect("the piece");
        assert_eq!(models.made[piece_model], b"part 0x42");
        assert!((models.live[&piece_model].translation.x - 140.0).abs() < f32::EPSILON);
        assert!(scene.object_drawn(piece));
        assert_eq!(
            models.made[scene.object_model(innards).expect("the innards")],
            b"innards.cmp"
        );
        // Detached once; the owner's model may go without the piece's.
        scene.update(&mut models, &f);
        assert_eq!(models.detached.len(), 1);
        objects.unregister(station);
        let mut f = frame(&objects, &view, ALL);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        assert_eq!(models.destroyed, [owner_model]);
        assert!(scene.object_drawn(piece));
        // DEBRIS off: no debris drawn.
        let off = SceneOptions {
            debris: false,
            ..ALL
        };
        let mut f = frame(&objects, &view, off);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        assert!(!scene.object_drawn(piece) && !scene.object_drawn(innards));
    }

    /// A [`View`] whose object 1 lost these parts in place.
    struct Broken(View, Vec<u32>);

    impl ObjectView for Broken {
        fn pose(&self, object: &ClientObject) -> Option<ObjectPose> {
            self.0.pose(object)
        }
        fn model_file(&self, object: &ClientObject) -> Option<Vec<u8>> {
            self.0.model_file(object)
        }
        fn vanished_parts(&self, object: &ClientObject) -> Vec<u32> {
            if object.id == 1 {
                self.1.clone()
            } else {
                Vec::new()
            }
        }
    }

    /// PT149: a part that goes in place leaves its owner's model once, after
    /// the frame's debris took its own part; an object whose parts are back
    /// gets its model anew.
    #[test]
    fn a_vanished_part_leaves_the_model_after_the_debris() {
        use game_sim::object::ObjHandle;
        let poses = || {
            View(vec![
                (1, pose(100.0, 50.0, 0), b"station.cmp"),
                (2, pose(140.0, 5.0, 0), b""),
            ])
        };
        let view = Broken(poses(), vec![0x43]);
        let mut objects = ClientObjects::default();
        let owner = ObjHandle::from_key(7);
        let station = objects.register(
            ClientObject {
                handle: Some(owner),
                ..object(1, ClientObjectKind::Solar)
            },
            &view,
        );
        let piece = objects.register(object(2, ClientObjectKind::Object), &view);
        let pieces = [(piece, owner, 0x42)];
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        let mut f = frame(&objects, &view, ALL);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        scene.update(&mut models, &f);
        let model = scene.object_model(station).expect("the station");
        assert_eq!(models.detached, [(model, 0x42), (model, 0x43)]);
        assert_eq!(models.destroyed.len(), 1);
        assert_eq!(models.made[models.destroyed[0]], b"part 0x43");
        assert!(scene.object_drawn(station) && scene.object_drawn(piece));

        let whole = Broken(poses(), Vec::new());
        let mut f = frame(&objects, &whole, ALL);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        assert_eq!(models.destroyed[1..], [model]);
        scene.update(&mut models, &f);
        let anew = scene.object_model(station).expect("the station again");
        assert_eq!(models.made[anew], b"station.cmp");
        assert_ne!(anew, model);
    }

    /// PT48: a piece split off an object keeps its owner's archetype, whose
    /// companion holds the LOD pick (`FCliObj::LodPick`): the piece's entry
    /// takes the owner's pick (freeport7's 20000 in ng1's debris), not -1.
    #[test]
    fn a_split_piece_takes_its_owners_lod_pick() {
        use game_sim::object::ObjHandle;
        let view = View(vec![
            (1, pose(100.0, 50.0, 0), b"station.cmp"),
            (2, pose(140.0, 5.0, 0), b""),
        ]);
        let mut objects = ClientObjects::default();
        let owner_handle = ObjHandle::from_key(7);
        let station = objects.register(
            ClientObject {
                handle: Some(owner_handle),
                ..object(1, ClientObjectKind::Solar)
            },
            &view,
        );
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        scene
            .objects
            .get_mut(&station)
            .expect("the station")
            .lod_pick = 20000.0;
        let piece = objects.register(object(2, ClientObjectKind::Object), &view);
        let pieces = [(piece, owner_handle, 0x42)];
        let mut f = frame(&objects, &view, ALL);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        assert_eq!(
            scene.objects.get(&piece).expect("the piece").lod_pick,
            20000.0
        );
    }

    /// `FClientShipGameobj`'s pilot (PT42's open item, the doubled
    /// `objlight` rows of the C++'s ships): a ship whose companion names a
    /// `pilot_mesh` takes the `[Simple]`'s model at its `HpPilot`; a swept
    /// draw places it at the ship's frame times that one, shows it, and
    /// lights the ship a second time (two `objlight` notes); a ship without
    /// a `pilot_mesh` makes none.
    #[test]
    fn a_ship_draws_its_pilot_with_a_second_lighting_pass() {
        struct PilotView(View);
        impl ObjectView for PilotView {
            fn pose(&self, o: &ClientObject) -> Option<ObjectPose> {
                self.0.pose(o)
            }
            fn model_file(&self, o: &ClientObject) -> Option<Vec<u8>> {
                self.0.model_file(o)
            }
            fn hardpoint_ps(&self, _: &ClientObject, name: &[u8]) -> Option<Transform> {
                (name == b"HpPilot")
                    .then(|| Transform::new(Matrix::IDENTITY, Vector::new(0.0, 2.0, 5.0)))
            }
            fn simple_model(&self, simple: u32) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
                (simple == 77).then(|| (b"pilot.3db".to_vec(), Vec::new()))
            }
        }
        let view = PilotView(View(vec![
            (1, pose(100.0, 5.0, 0), b"fighter.cmp"),
            (2, pose(300.0, 5.0, 0), b"freighter.cmp"),
        ]));
        let mut objects = ClientObjects::default();
        let ship = objects.register(object(1, ClientObjectKind::Ship), &view);
        let other = objects.register(object(2, ClientObjectKind::Ship), &view);
        let mut cli = crate::cli_arch::CliArchDb::default();
        cli.ship_pilots.insert(1, 77);
        let mut models = Models::default();
        let mut scene = SpaceScene {
            record: true,
            ..SpaceScene::default()
        };
        let mut f = frame(&objects, &view, ALL);
        f.pilots = Some(&cli);
        scene.update(&mut models, &f);
        assert_eq!(
            models
                .made
                .iter()
                .filter(|m| m.as_slice() == b"pilot.3db")
                .count(),
            1,
            "{:?}",
            models.made
        );
        let pilot = scene.objects[&ship].pilot.as_ref().expect("the pilot");
        assert!(
            scene.objects[&other].pilot.is_none(),
            "no pilot_mesh, no pilot"
        );
        assert!(pilot.visible);
        let at = models.live[&pilot.model];
        assert_eq!(at.translation, Vector::new(100.0, 2.0, 5.0));
        assert_eq!(
            scene.light_notes.iter().filter(|n| n.0 == 1).count(),
            2,
            "the ship is lit twice"
        );
        assert_eq!(scene.light_notes.iter().filter(|n| n.0 == 2).count(), 1);
    }

    /// PT48: a shatter's owner leaves the client's objects on the frame its
    /// pieces appear (ng1's domes at f1452). Its entry, kept to the end of
    /// that update, still gives a piece its part of the owner's model and
    /// the owner's LOD pick, where the port gave the piece no model and -1.
    #[test]
    fn a_piece_finds_its_owner_gone_from_the_client_objects() {
        use game_sim::object::ObjHandle;
        let view = View(vec![
            (1, pose(100.0, 50.0, 0), b"dome.cmp"),
            (2, pose(140.0, 5.0, 0), b""),
        ]);
        let mut objects = ClientObjects::default();
        let owner_handle = ObjHandle::from_key(7);
        let dome = objects.register(
            ClientObject {
                handle: Some(owner_handle),
                ..object(1, ClientObjectKind::Solar)
            },
            &view,
        );
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        scene.objects.get_mut(&dome).expect("the dome").lod_pick = 20000.0;
        let owner_model = scene.objects.get(&dome).and_then(|e| e.model);
        objects.unregister(dome);
        let piece = objects.register(object(2, ClientObjectKind::Object), &view);
        let pieces = [(piece, owner_handle, 0x42)];
        let mut f = frame(&objects, &view, ALL);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        let entry = scene.objects.get(&piece).expect("the piece");
        assert_eq!(entry.lod_pick, 20000.0);
        assert!(entry.model.is_some(), "the piece has its part");
        assert_eq!(models.detached, [(owner_model.expect("the dome's"), 0x42)]);
        assert!(!scene.objects.contains_key(&dome), "the dome's entry goes");
    }

    /// PT48: the server's reap hands an object over to a new world handle
    /// (O64) after its entry is made; a piece split off it later names the
    /// new handle (ng1's dome girders, `piecemodel` in run 50163068087), so
    /// the entry follows the client's record to it.
    #[test]
    fn a_piece_finds_its_owner_after_a_hand_over() {
        use game_sim::object::ObjHandle;
        let view = View(vec![
            (1, pose(100.0, 50.0, 0), b"dome.cmp"),
            (2, pose(140.0, 5.0, 0), b""),
        ]);
        let mut objects = ClientObjects::default();
        let old = ObjHandle::from_key(8);
        let new = ObjHandle::from_key(0x1_0000_0008);
        let dome = objects.register(
            ClientObject {
                handle: Some(old),
                ..object(1, ClientObjectKind::Solar)
            },
            &view,
        );
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        let owner_model = scene.objects.get(&dome).and_then(|e| e.model);
        objects.get_mut(dome).expect("the dome").handle = Some(new);
        scene.update(&mut models, &frame(&objects, &view, ALL));
        objects.unregister(dome);
        let piece = objects.register(object(2, ClientObjectKind::Object), &view);
        let pieces = [(piece, new, 0x42)];
        let mut f = frame(&objects, &view, ALL);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        assert!(
            scene
                .objects
                .get(&piece)
                .expect("the piece")
                .model
                .is_some(),
            "the piece has its part"
        );
        assert_eq!(models.detached, [(owner_model.expect("the dome's"), 0x42)]);
    }

    /// PT48: the LOD pick is the archetype companion's
    /// (`FCliObj::LodPick`), so a piece of an archetype whose object loaded
    /// its model reads it even when its owner never had an entry.
    #[test]
    fn a_piece_reads_its_archetypes_lod_pick() {
        use game_sim::object::ObjHandle;
        let view = View(vec![(2, pose(140.0, 5.0, 0), b"")]);
        let mut objects = ClientObjects::default();
        let piece = objects.register(object(2, ClientObjectKind::Object), &view);
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        scene.arch_lod_picks.insert(2, 20000.0);
        let pieces = [(piece, ObjHandle::from_key(7), 0x42)];
        let mut f = frame(&objects, &view, ALL);
        f.pieces = &pieces;
        scene.update(&mut models, &f);
        assert_eq!(
            scene.objects.get(&piece).expect("the piece").lod_pick,
            20000.0
        );
    }

    /// D1432: loot (manager kind 7) is drawn as debris is, behind
    /// "DEBRIS", with its archetype's model.
    #[test]
    fn loot_is_drawn_with_the_debris() {
        let view = View(vec![(4, pose(120.0, 3.0, 0), b"loot_crate.cmp")]);
        let mut objects = ClientObjects::default();
        let crate_key = objects.register(object(4, ClientObjectKind::Loot), &view);
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        scene.update(&mut models, &frame(&objects, &view, ALL));
        let model = scene
            .object_model(crate_key)
            .expect("the container's model");
        assert_eq!(models.made[model], b"loot_crate.cmp");
        assert!(scene.object_drawn(crate_key));
        let off = SceneOptions {
            debris: false,
            ..ALL
        };
        scene.update(&mut models, &frame(&objects, &view, off));
        assert!(!scene.object_drawn(crate_key), "DEBRIS off");
    }

    /// D1437/D1438: `EquippedObjSubmitDraw`'s cloak. Fading (cloak above
    /// 0) a ship's model gets `1 - cloak` as its root's instance value: a
    /// veilborn one without the cloak material, any other with it. The
    /// object pass notes the value the last draw stored. Cloaked to 1 the
    /// ship is not drawn (`Slot17c`). Back at 0 the value goes once.
    #[test]
    fn a_cloaking_ship_fades_then_hides() {
        use std::cell::Cell;
        struct Cloaked {
            inner: View,
            cloak: Cell<f32>,
            veilborn: bool,
        }
        impl ObjectView for Cloaked {
            fn pose(&self, o: &ClientObject) -> Option<ObjectPose> {
                self.inner.pose(o)
            }
            fn model_file(&self, o: &ClientObject) -> Option<Vec<u8>> {
                self.inner.model_file(o)
            }
            fn cloak_percent(&self, _: &ClientObject) -> Option<f32> {
                Some(self.cloak.get())
            }
            fn veilborn(&self, _: &ClientObject) -> bool {
                self.veilborn
            }
        }
        for veilborn in [true, false] {
            let view = Cloaked {
                inner: View(vec![(1, pose(100.0, 10.0, 0), b"nomad.cmp")]),
                cloak: Cell::new(0.7),
                veilborn,
            };
            let mut objects = ClientObjects::default();
            let ship = objects.register(object(1, ClientObjectKind::Ship), &view);
            let mut models = Models::default();
            let mut scene = SpaceScene {
                record: true,
                ..SpaceScene::default()
            };
            scene.update(&mut models, &frame(&objects, &view, ALL));
            let model = scene.object_model(ship).expect("the model");
            let opacity = (1.0 - f64::from(0.7f32)) as f32;
            assert_eq!(models.cloaks, [(model, Some(opacity), !veilborn)]);
            assert_eq!(scene.notes[0].ival, None, "nothing stored before the draw");
            scene.update(&mut models, &frame(&objects, &view, ALL));
            assert_eq!(scene.notes[0].ival, Some(opacity.to_bits()));
            // Fully cloaked: not drawn, the value kept.
            view.cloak.set(1.0);
            scene.update(&mut models, &frame(&objects, &view, ALL));
            assert!(!scene.object_drawn(ship));
            assert_eq!(models.cloaks.len(), 2);
            // Uncloaked: drawn, the value removed once.
            view.cloak.set(0.0);
            scene.update(&mut models, &frame(&objects, &view, ALL));
            scene.update(&mut models, &frame(&objects, &view, ALL));
            assert!(scene.object_drawn(ship));
            assert_eq!(models.cloaks.last(), Some(&(model, None, false)));
            assert_eq!(models.cloaks.len(), 3);
        }
    }

    /// D1412/D1438: `FClientDebrisGameobj::Slot17c`. A debris piece the
    /// camera's frustum leaves out (or one past its `LodPick`) is noted
    /// for its flag to clear; one in view is not; without a frustum no
    /// pick runs.
    #[test]
    fn debris_out_of_view_is_noted_for_its_end() {
        use neuron_client::ui::camera::Camera;
        use neuron_client::ui::widescreen::Surface;
        let ahead = ObjectPose {
            position: Vector {
                x: 0.0,
                y: 0.0,
                z: -100.0,
            },
            ..pose(0.0, 5.0, 0)
        };
        let aside = pose(500.0, 5.0, 0);
        let view = View(vec![(1, ahead, b"piece.cmp"), (2, aside, b"piece.cmp")]);
        let mut objects = ClientObjects::default();
        let near = objects.register(object(1, ClientObjectKind::Object), &view);
        let far = objects.register(object(2, ClientObjectKind::Object), &view);
        let mut camera = Camera::new(Surface::new(1024, 768));
        let transform = camera.view_transform();
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        let mut f = frame(&objects, &view, ALL);
        f.frustum = Some((transform, &camera));
        scene.update(&mut models, &f);
        assert_eq!(scene.debris_out_of_view, [far]);
        assert!(!scene.debris_out_of_view.contains(&near));
        // DEBRIS off: not enqueued, no pick.
        let mut f = frame(
            &objects,
            &view,
            SceneOptions {
                debris: false,
                ..ALL
            },
        );
        f.frustum = Some((transform, &camera));
        scene.update(&mut models, &f);
        assert!(scene.debris_out_of_view.is_empty());
        scene.update(&mut models, &frame(&objects, &view, ALL));
        assert!(scene.debris_out_of_view.is_empty(), "no frustum");
    }

    /// `GameobjPickLod`'s high word (PT41): 0 inside `distance_render`,
    /// whatever the `LodPick`; 1 past it; 2 past the `LodPick` too; with
    /// no `distance_render` only the `LodPick` counts, and a distance equal
    /// to a bound is not past it.
    #[test]
    fn the_lod_pick_high_word_reads_the_render_distance_first() {
        let d = 100.0 * 100.0;
        assert_eq!(lod_high_word(d, 150.0, 50.0), 0, "inside distance_render");
        assert_eq!(lod_high_word(d, 80.0, 200.0), 1);
        assert_eq!(lod_high_word(d, 80.0, 50.0), 2);
        assert_eq!(lod_high_word(d, -1.0, 50.0), 2);
        assert_eq!(lod_high_word(d, -1.0, 100.0), 0, "at the LodPick");
        assert_eq!(lod_high_word(d, 100.0, 50.0), 2, "at distance_render");
        assert_eq!(lod_high_word(d, -1.0, -1.0), 0);
        let centre = Vector {
            x: 3.0,
            y: 4.0,
            z: 12.0,
        };
        assert_eq!(view_distance_sq(centre), 169.0);
    }

    /// `FClientDebrisGameobj::Slot17c` on `GameobjPickLod`'s answer: out of
    /// the view, or past the `LodPick` unless inside `distance_render`
    /// (which ends the pick with the high word 0), clears the flag.
    #[test]
    fn a_piece_inside_its_render_distance_keeps_its_flag() {
        use neuron_client::ui::camera::Camera;
        use neuron_client::ui::widescreen::Surface;
        let mut camera = Camera::new(Surface::new(1024, 768));
        let view = camera.view_transform();
        let at = |x: f32, z: f32| transform_xform(&view, Vector { x, y: 0.0, z });
        let ahead = at(0.0, -100.0);
        assert!(!debris_pick_clears_flag(&camera, ahead, 5.0, 0.0, 0.0));
        assert!(debris_pick_clears_flag(
            &camera,
            at(500.0, 0.0),
            5.0,
            0.0,
            0.0
        ));
        // Past a `LodPick` of 50 at 100.
        assert!(debris_pick_clears_flag(&camera, ahead, 5.0, 0.0, 50.0));
        // Inside a `distance_render` of 150 the pick ends there.
        assert!(!debris_pick_clears_flag(&camera, ahead, 5.0, 150.0, 50.0));
        // Past a `distance_render` of 80 the `LodPick` decides.
        assert!(debris_pick_clears_flag(&camera, ahead, 5.0, 80.0, 50.0));
        assert!(!debris_pick_clears_flag(&camera, ahead, 5.0, 80.0, 200.0));
    }

    /// `GameobjSubmitDraw`'s environment map: with perf slot 0 above 0 an
    /// object whose archetype names an `envmap_material` draws with it
    /// while the camera is inside its `distance_render` (or it has none)
    /// and no cloak override holds the draw; slot 0 at 0 draws none.
    #[test]
    fn an_envmapped_hull_draws_its_environment_map_near() {
        use std::cell::Cell;
        struct Mapped {
            inner: View,
            distance_render: f32,
            cloak: Cell<f32>,
        }
        impl ObjectView for Mapped {
            fn pose(&self, o: &ClientObject) -> Option<ObjectPose> {
                self.inner.pose(o)
            }
            fn model_file(&self, o: &ClientObject) -> Option<Vec<u8>> {
                self.inner.model_file(o)
            }
            fn envmap(&self, _: &ClientObject) -> Option<(Vec<u8>, f32)> {
                Some((b"envmapbasic".to_vec(), self.distance_render))
            }
            fn cloak_percent(&self, _: &ClientObject) -> Option<f32> {
                Some(self.cloak.get())
            }
        }
        let name = Some(b"envmapbasic".to_vec());
        // The ship is 100 from the camera.
        for (distance_render, slot, want) in [
            (-1.0, 1.0, name.clone()),
            (200.0, 1.0, name.clone()),
            (50.0, 1.0, None),
            (-1.0, 0.0, None),
        ] {
            let view = Mapped {
                inner: View(vec![(1, pose(100.0, 10.0, 0), b"ship.cmp")]),
                distance_render,
                cloak: Cell::new(0.0),
            };
            let mut objects = ClientObjects::default();
            let ship = objects.register(object(1, ClientObjectKind::Ship), &view);
            let mut models = Models::default();
            let mut scene = SpaceScene {
                envmap_slot: slot,
                ..SpaceScene::default()
            };
            scene.update(&mut models, &frame(&objects, &view, ALL));
            let model = scene.object_model(ship).expect("the model");
            assert_eq!(
                models.envmaps,
                [(model, want.clone())],
                "distance_render {distance_render}, slot {slot}"
            );
            // A cloak's override material holds the draw: no envmap.
            view.cloak.set(0.5);
            scene.update(&mut models, &frame(&objects, &view, ALL));
            assert_eq!(models.envmaps.last(), Some(&(model, None)));
        }
    }

    /// PT299: `GameobjUpdateDrawLighting`: with the effects at full detail
    /// their lights (an explosion's here) light the ships and stations
    /// near them, never a planet; below it no object.
    #[test]
    fn the_effects_lights_light_the_objects_at_full_detail() {
        let view = View(vec![
            (1, pose(100.0, 5.0, 0), b"ship.cmp"),
            (2, pose(120.0, 5.0, 0x100), b"station.cmp"),
            (3, pose(140.0, 5.0, 2), b"planet.sph"),
        ]);
        let mut objects = ClientObjects::default();
        objects.register(object(1, ClientObjectKind::Ship), &view);
        objects.register(object(2, ClientObjectKind::Solar), &view);
        objects.register(object(3, ClientObjectKind::Solar), &view);
        let mut effects = crate::game_light::GameLights::default();
        effects.create_point([110.0, 0.0, 0.0], [255, 128, 0], 60.0);
        for (full, want) in [
            (true, [(1, true, 1), (2, true, 1), (3, false, 0)]),
            (false, [(1, false, 0), (2, false, 0), (3, false, 0)]),
        ] {
            let mut scene = SpaceScene {
                record: true,
                ..SpaceScene::default()
            };
            scene.lights.game = effects.enabled_lights();
            let mut f = frame(&objects, &view, ALL);
            f.lighting.lighting = true;
            f.lighting.effects = full;
            scene.update(&mut Models::default(), &f);
            let lit: Vec<_> = scene
                .light_notes
                .iter()
                .map(|(id, _, flag, lighting)| (*id, *flag, lighting.lights.len()))
                .collect();
            assert_eq!(lit, want, "full detail: {full}");
        }
    }

    /// PT48: `GameobjSubmitDraw` sweeps an object's effect list (its
    /// running lights tick and draw) only for a LOD pick in the view whose
    /// high word is 0: inside the archetype's `distance_render`, or with
    /// none. A drawn ship out of the view, or past that distance, is not
    /// swept.
    #[test]
    fn only_a_near_ship_in_view_sweeps_its_lights() {
        use neuron_client::ui::camera::Camera;
        use neuron_client::ui::widescreen::Surface;
        struct Ranged {
            inner: View,
            distance_render: f32,
        }
        impl ObjectView for Ranged {
            fn pose(&self, o: &ClientObject) -> Option<ObjectPose> {
                self.inner.pose(o)
            }
            fn model_file(&self, o: &ClientObject) -> Option<Vec<u8>> {
                self.inner.model_file(o)
            }
            fn distance_render(&self, _: &ClientObject) -> f32 {
                self.distance_render
            }
        }
        let ahead = ObjectPose {
            position: Vector {
                x: 0.0,
                y: 0.0,
                z: -100.0,
            },
            ..pose(0.0, 5.0, 0)
        };
        // The ahead ship is 100 from the camera; the other is beside it.
        for (distance_render, want) in [(-1.0, true), (200.0, true), (50.0, false)] {
            let view = Ranged {
                inner: View(vec![
                    (1, ahead, b"ship.cmp"),
                    (2, pose(500.0, 5.0, 0), b"ship.cmp"),
                ]),
                distance_render,
            };
            let mut objects = ClientObjects::default();
            let near = objects.register(object(1, ClientObjectKind::Ship), &view);
            let aside = objects.register(object(2, ClientObjectKind::Ship), &view);
            let mut camera = Camera::new(Surface::new(1024, 768));
            let transform = camera.view_transform();
            let mut models = Models::default();
            let mut scene = SpaceScene::default();
            let mut f = frame(&objects, &view, ALL);
            f.frustum = Some((transform, &camera));
            scene.update(&mut models, &f);
            assert!(scene.object_drawn(near) && !scene.object_drawn(aside));
            assert_eq!(
                scene.object_swept(near),
                want,
                "distance_render {distance_render}"
            );
            assert!(!scene.object_swept(aside), "out of the view");
        }
    }

    /// PT295: `EnqueueObject` queues only what its LOD pick finds in the
    /// view, and `GameobjSubmitDraw` lights only what it draws. A far planet
    /// behind the camera is hidden: its lights would colour the waypoint's
    /// marker, which is drawn under the light left before it (run `wp1`).
    #[test]
    fn a_far_planet_out_of_the_view_is_not_drawn() {
        use neuron_client::ui::camera::Camera;
        use neuron_client::ui::widescreen::Surface;
        let at = |z: f32| ObjectPose {
            position: Vector { x: 0.0, y: 0.0, z },
            ..pose(0.0, 1000.0, 1)
        };
        let mut view = View(vec![
            (1, at(-50_000.0), b"planet.sph"),
            (2, at(50_000.0), b"planet.sph"),
        ]);
        let mut objects = ClientObjects::default();
        let ahead = objects.register(object(1, ClientObjectKind::Solar), &view);
        let behind = objects.register(object(2, ClientObjectKind::Solar), &view);
        let mut camera = Camera::new(Surface::new(1024, 768));
        let transform = camera.view_transform();
        let mut models = Models::default();
        let mut scene = SpaceScene::default();
        for turned in [false, true] {
            let mut f = frame(&objects, &view, ALL);
            f.frustum = Some((transform, &camera));
            scene.update(&mut models, &f);
            let drawn = [ahead, behind].map(|key| scene.object_drawn(key));
            assert_eq!(drawn, [!turned, turned]);
            // The two change places.
            view.0[0].1 = at(50_000.0);
            view.0[1].1 = at(-50_000.0);
        }
    }

    /// PT301: a sun's own draw is queued within the pass's far plane only,
    /// which ends with the fog inside a nebula. Its glow there is the star
    /// list's alone: its own, all fog, would cover it (fr05's second sun).
    #[test]
    fn a_sun_beyond_the_fog_is_drawn_by_the_star_list_alone() {
        use crate::environment::fields::{FieldOptions, SpaceFields, SpaceNebula};
        use neuron_client::ui::camera::Camera;
        use neuron_client::ui::widescreen::Surface;
        let ahead = ObjectPose {
            position: Vector::new(0.0, 0.0, -13_000.0),
            ..pose(0.0, 1000.0, 1)
        };
        let view = View(vec![(1, ahead, b"sun.sph")]);
        let mut objects = ClientObjects::default();
        objects.register(object(1, ClientObjectKind::Solar), &view);
        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = Vector::new(100_000.0, 100_000.0, 100_000.0);
        let mut camera = Camera::new(Surface::new(1024, 768));
        let transform = camera.view_transform();
        for (fog_far, own) in [(1600.0, false), (19_000.0, true)] {
            let mut nebula = SpaceNebula::new(zone.clone(), fog_far, 0.0);
            nebula.fog_far = fog_far;
            let fields = crate::space_effects::FieldFrame {
                replaced: Default::default(),
                overlay: None,
                nebulae: vec![nebula],
                fields: SpaceFields {
                    controller: Some(0),
                    enclosure: 2,
                    radius_sq: 0.0,
                },
                options: FieldOptions {
                    effects: true,
                    nebula: true,
                },
                camera: Vector::ZERO,
                queue: Vec::new(),
            };
            let mut f = frame(&objects, &view, ALL);
            f.fields = Some(&fields);
            f.frustum = Some((transform, &camera));
            let mut models = Models::default();
            let mut scene = SpaceScene::default();
            scene.stars.insert(1, Default::default());
            scene.update(&mut models, &f);
            let [sun] = scene.star_billboards.as_slice() else {
                panic!("one sun: {:?}", scene.star_billboards);
            };
            assert_eq!(sun.node.is_some(), own, "fog to {fog_far}");
        }
    }

    /// PT48: `GameobjPickLod` classifies `Slot178`'s sphere, the physical
    /// radius about its world centre, against the view. A ship just
    /// outside the view by its model's extent but inside it by its physical
    /// sphere is queued and swept (ng1's lifeboat at opening-2040).
    #[test]
    fn the_pick_classifies_the_physical_sphere() {
        use neuron_client::ui::camera::Camera;
        use neuron_client::ui::widescreen::Surface;
        struct Physical {
            inner: View,
            sphere: Option<(f32, Vector)>,
        }
        impl ObjectView for Physical {
            fn pose(&self, o: &ClientObject) -> Option<ObjectPose> {
                self.inner.pose(o)
            }
            fn model_file(&self, o: &ClientObject) -> Option<Vec<u8>> {
                self.inner.model_file(o)
            }
            fn physical_sphere(&self, _: &ClientObject) -> Option<(f32, Vector)> {
                self.sphere
            }
        }
        let at = Vector {
            x: 150.0,
            y: 0.0,
            z: -100.0,
        };
        let edge = ObjectPose {
            position: at,
            ..pose(0.0, 5.0, 0)
        };
        for (sphere, want) in [(None, false), (Some((100.0, at)), true)] {
            let view = Physical {
                inner: View(vec![(1, edge, b"ship.cmp")]),
                sphere,
            };
            let mut objects = ClientObjects::default();
            let ship = objects.register(object(1, ClientObjectKind::Ship), &view);
            let mut camera = Camera::new(Surface::new(1024, 768));
            let transform = camera.view_transform();
            let mut models = Models::default();
            let mut scene = SpaceScene::default();
            let mut f = frame(&objects, &view, ALL);
            f.frustum = Some((transform, &camera));
            scene.update(&mut models, &f);
            assert_eq!(scene.object_swept(ship), want, "{sphere:?}");
        }
    }

    /// D1427: in a field the suns' billboards take the controller's
    /// factors: alpha the fog amount times `sun_burnthrough_intensity`,
    /// scale `sun_burnthrough_scaler`; outside, 1 and 1.
    #[test]
    fn the_suns_burn_through_a_fields_fog() {
        use crate::environment::fields::{FieldOptions, SpaceFields, SpaceNebula};
        assert_eq!(star_factors(None), (1.0, 1.0));
        let mut n = SpaceNebula::new(game_sim::data::zone::Zone::new(0), 100.0, 0.0);
        n.fog_amount = 0.5;
        n.sun_burnthrough = [0.5, 1.75];
        let mut frame = crate::space_effects::FieldFrame {
            replaced: Default::default(),
            overlay: None,
            queue: Vec::new(),
            nebulae: vec![n],
            fields: SpaceFields::default(),
            options: FieldOptions {
                effects: true,
                nebula: true,
            },
            camera: Vector::ZERO,
        };
        assert_eq!(star_factors(Some(&frame)), (1.0, 1.0), "outside");
        frame.fields.controller = Some(0);
        frame.fields.enclosure = 1;
        assert_eq!(star_factors(Some(&frame)), (0.25, 1.75));
    }
}
