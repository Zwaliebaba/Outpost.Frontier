//! The 3D ship view (`ship_view_control.cpp`, the factory class
//! "ShipViewControl"): a control that shows a ship archetype and its
//! equipment in a box of the window, lit by three lights, turned by the
//! mouse.
//!
//! The port: the construction with its three lights, `Create` (with its
//! INI keys), `Init` (`WinControl::CreateShipViewControl`), `SetPosition`
//! (`Win3D`'s own), `SetProperty`'s two own messages, the selection
//! (`SelectHpClass`, `SelectEquipDesc`, `SelectGood`), and the ship
//! (P6.8): `LoadShip` / `LoadMesh` (the archetype's mesh with its
//! companion's material files, framed by `SetInstance` and `PlaceCamera`),
//! `Update` (the turn by `rot_speed` and the frame time, the hull
//! re-centred on its long axis while no equipment is shown, the screen
//! box), `HitTest` (the screen box) and `Draw` (the light rig, the camera
//! in the screen box, the depth clear and the instance),
//! `LoadEquipment`'s models on the ship's hardpoints (`FEquipVisualSet`),
//! the mouse's drag (`DragRotate`, `SetDragYpr`, `SetObjectYpr`) and the
//! player's ship's damaged parts (`crate::ship_damage`). The
//! reference loads the mountpoint markers and never draws them (D1143);
//! the selected instance is never seen (D1148).

use neuron_client::engine::light::EngineLight;
use neuron_client::render::ff::lights::LightData;
use neuron_client::ui::control::{ControlMesh, WinControl, base};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{
    DrawHost, MeshPass, NodeId, Payload, Property, Ui, Widget, WindowFov, WindowView,
};
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::num::trunc_to_i32;

use crate::hud::steer::{rotate_rows_01, rotate_rows_12, rotation_y};

/// The factory class.
pub const CLASS: &[u8] = b"ShipViewControl";
const CLASS_NAME: &str = "ShipViewControl";

/// `G_HudChromeColorRgba`, the default rectangle and wire colours.
const HUD_CHROME_RGBA: [u8; 4] = [0x87, 0xc3, 0xe0, 0xc0];

/// `kDegToRad`, the `float` 0.01745329238474369.
const DEG_TO_RAD: f32 = f32::from_bits(0x3C8E_FA35);

/// The three lights' directions before their normalising and negation.
const LIGHT_DIRECTIONS: [[f32; 3]; 3] =
    [[1.0, 1.0, -1.0], [-0.965, 0.259, 0.965], [-1.0, -1.0, 1.0]];
/// The three lights' colours.
const LIGHT_COLOURS: [[u8; 3]; 3] = [[0xff, 0xff, 0xff], [0x32, 0x46, 0x64], [0x32, 0x46, 0x64]];
/// The lights' keys on the pipeline (the reference keys a light by the
/// address of its `D3DLIGHT8`, D205): one rig for every ship view, as
/// only one draws at a time.
const LIGHT_KEYS: [u64; 3] = [
    0x5356_4c00_0000_0000,
    0x5356_4c00_0000_0001,
    0x5356_4c00_0000_0002,
];
/// `RenderInstance`'s flag word in the draw.
const RENDER_FLAGS: u32 = 0x300;
/// `Win3DDisable(0xb71)`: the depth test.
const CAP_DEPTH_TEST: u32 = 0xb71;
/// `D3DRS_ZENABLE`, `D3DRS_ZFUNC`, `D3DRS_ZWRITEENABLE`.
const RS_ZENABLE: u32 = 7;
const RS_ZFUNC: u32 = 23;
const RS_ZWRITEENABLE: u32 = 14;
/// The camera's planes `ComputeScreenRect` sets.
const Z_NEAR: f32 = 0.1;
const Z_FAR: f32 = 10_000.0;
/// `SetInstance`'s distance with a fixed distance.
const FIXED_DISTANCE: f32 = 14.0;

/// `BuildYprOrientation`: `HudMatrixRotationY` by the yaw, then the rows
/// turned by the pitch and the roll, each angle `deg * kDegToRad` stored
/// as a `float`.
#[must_use]
pub fn ypr_orientation(ypr: [f32; 3]) -> Matrix {
    let rad = |v: f64| (v * f64::from(DEG_TO_RAD)) as f32;
    let mut m = rotation_y(rad(f64::from(ypr[0])));
    rotate_rows_12(&mut m, rad(f64::from(ypr[1])));
    rotate_rows_01(&mut m, rad(f64::from(ypr[2])));
    m
}

/// The constructor's three directional lights: each direction normalised
/// through `1 / sqrtf(y² + z² + x²)` and negated (`EngineLightSetDirection`),
/// its colour bytes, the pipeline light kept.
#[must_use]
pub fn light_rig() -> [(u64, LightData); 3] {
    let light = |i: usize| {
        let [x, y, z] = LIGHT_DIRECTIONS[i];
        let (fx, fy, fz) = (f64::from(x), f64::from(y), f64::from(z));
        // `sqrtf` of the float sum, the reciprocal stored as a float.
        let sum = (fy * fy + fz * fz + fx * fx) as f32;
        let inverse = (1.0 / f64::from(sum.sqrt())) as f32;
        let dir = [x, y, z].map(|v| -((f64::from(v) * f64::from(inverse)) as f32));
        let mut l = EngineLight::new(-1);
        l.set_type(3, false);
        l.set_direction(dir);
        l.set_color_bytes(LIGHT_COLOURS[i]);
        (LIGHT_KEYS[i], l.light_data())
    };
    [light(0), light(1), light(2)]
}

/// A `float` store of `v`.
fn f(v: f64) -> f32 {
    v as f32
}

/// `ShipViewControl`'s `WinControl` face and the view's settings.
pub struct ShipViewControl {
    pub control: WinControl,
    /// `+0x46c` `rot_speed`.
    pub rot_speed: [f32; 3],
    /// `+0x45c` `offset`: the view's offset.
    pub view_offset: [f32; 3],
    /// `+0x37c` `object_ypr`.
    pub object_ypr: [f32; 3],
    /// `+0x488` `viewSize`.
    pub view_size: [f32; 3],
    /// `+0x4f9`: bit 2 the rectangle shown, bit 3 the wire frame.
    pub view_flags: u8,
    /// `+0x4c0`, `+0x4bc`: the bytes R, G, B, A.
    pub rect_color: [u8; 4],
    pub wire_color: [u8; 4],
    /// `+0x500`.
    pub mode: i32,
    /// `+0x4d0`: the vertical field of view.
    pub fov_y: f32,
    /// The ship (`LoadShip`), its hardpoints and their items
    /// (`LoadEquipment`), the hardpoint list.
    pub hardpoints: super::ship_hardpoints::ShipHardpoints,
    /// `SelHpClass`, `SelWeapon`, `SelShield` (`+0x4fc` to `+0x504`): the
    /// selected item's hp class and mount types, which the draw marks
    /// on the ship (D1143).
    pub selection: super::ship_hardpoints::GoodMount,
    /// `SelInstance` (`+0x508`): the selected equipment instance, -1 for
    /// none.
    pub sel_instance: i64,
    /// `ObjectOrientation`: `object_ypr` built (`BuildYprOrientation`).
    pub object_orientation: Matrix,
    /// `ShipHolder`: the ship's instance; `Instance` is -1 without it.
    pub ship: Option<Box<dyn ControlMesh>>,
    /// `Visuals`: the equipment's models on the ship's hardpoints
    /// (`LoadEquipment`), dropped before the ship.
    pub visuals: Option<ShipViewVisuals>,
    /// `ShipId`: the archetype `LoadShip` last loaded.
    pub ship_arch_id: u32,
    /// `Visuals` is set: `LoadEquipment` ran with a list, so `Update`
    /// does not re-centre the hull.
    pub equipment_shown: bool,
    /// `Center` and `Distance` (`SetInstance`).
    pub center: [f32; 3],
    pub distance: f32,
    /// `Camera.World`: the eye `PlaceCamera` set, `None` before.
    pub eye: Option<Transform>,
    /// `ScreenRect`: the view's box on the screen, all 0 for none.
    pub screen_rect: [i32; 4],
    /// `RotAccum`: the turn so far.
    pub rot_accum: [f32; 3],
    /// `AttachPos`: the parent hardpoint's position (none in the port's
    /// windows, which pass no hardpoint).
    pub attach_pos: [f32; 3],
    /// `Ambient`: the rig's ambient, black.
    pub ambient: [u8; 3],
    /// `Lights`: the three directional lights.
    pub lights: [(u64, LightData); 3],
    /// The damage meshes hung on the ship (`GfShipApplyCollisionDamage`),
    /// dropped before it.
    pub damage_parts: Vec<Box<dyn ControlMesh>>,
    /// `DragLast`: the mouse's angles at the drag's last step.
    pub drag_last: [f32; 3],
    /// `DragYpr`: the angles the drag turns.
    pub drag_ypr: [f32; 3],
}

impl Default for ShipViewControl {
    /// `ShipViewControl::ShipViewControl` (the view's own fields; the
    /// lights and the camera are D1143's).
    fn default() -> Self {
        Self {
            control: WinControl::default(),
            rot_speed: [0.0; 3],
            view_offset: [0.0; 3],
            object_ypr: [0.0; 3],
            view_size: [0.0; 3],
            view_flags: 0,
            rect_color: HUD_CHROME_RGBA,
            wire_color: HUD_CHROME_RGBA,
            mode: 2,
            fov_y: 25.0,
            hardpoints: super::ship_hardpoints::ShipHardpoints::default(),
            selection: super::ship_hardpoints::GoodMount::default(),
            sel_instance: -1,
            object_orientation: Matrix::IDENTITY,
            ship: None,
            visuals: None,
            ship_arch_id: 0,
            equipment_shown: false,
            center: [0.0; 3],
            distance: 0.0,
            eye: None,
            screen_rect: [0; 4],
            rot_accum: [0.0; 3],
            attach_pos: [0.0; 3],
            ambient: [0; 3],
            lights: light_rig(),
            damage_parts: Vec::new(),
            drag_last: [0.0; 3],
            drag_ypr: [0.0; 3],
        }
    }
}

/// `FEquipVisualSet` on the view's ship: its `HardpointSummary`, and per
/// hardpoint the item's model (`Instances`) and archetype (`ArchIds`, 0
/// for none).
pub struct ShipViewVisuals {
    pub summary: game_sim::object::bounds::HardpointSummary,
    pub models: Vec<Option<Box<dyn ControlMesh>>>,
    pub arch_ids: Vec<u32>,
}

impl ShipViewVisuals {
    /// The models attached.
    #[must_use]
    pub fn attached(&self) -> usize {
        self.models.iter().flatten().count()
    }
}

/// The arguments of `ShipViewControl::Init` (the hardpoint left out: the
/// windows that call it pass none).
#[derive(Clone, Debug, Default)]
pub struct ShipViewInit {
    pub rot_speed: [f32; 3],
    pub offset: [f32; 3],
    pub ypr: [f32; 3],
    pub view_size: [f32; 3],
    pub show_rect: bool,
    pub show_wire: bool,
    /// The colours as the reference's dwords (bytes R, G, B, A in memory).
    pub rect_color: u32,
    pub wire_color: u32,
}

impl ShipViewControl {
    /// `ShipViewControl::Init`.
    pub fn init(&mut self, init: &ShipViewInit) {
        self.rot_speed = init.rot_speed;
        self.view_offset = init.offset;
        self.object_ypr = init.ypr;
        self.object_orientation = ypr_orientation(self.object_ypr);
        self.view_size = init.view_size;
        let mut bits = (self.view_flags & !4) | if init.show_rect { 4 } else { 0 };
        bits = (bits & !8) | if init.show_wire { 8 } else { 0 };
        self.view_flags = bits;
        self.rect_color = init.rect_color.to_le_bytes();
        self.wire_color = init.wire_color.to_le_bytes();
    }

    /// `SelectHpClass`, `SelectEquipDesc` and `SelectGood`, which differ
    /// only in where the hp class comes from: the selection's hp class
    /// and mount types, view flag 0x20 set to `flag` and 0x10 cleared,
    /// no instance.
    pub fn select_mount(&mut self, mount: super::ship_hardpoints::GoodMount, flag: bool) {
        self.selection = mount;
        self.view_flags = (self.view_flags & 0xcf) | if flag { 0x20 } else { 0 };
        self.sel_instance = -1;
    }

    /// `SetObjectYpr`: the angles and the orientation built from them.
    pub fn set_object_ypr(&mut self, ypr: [f32; 3]) {
        self.object_ypr = ypr;
        self.object_orientation = ypr_orientation(ypr);
    }

    /// `SetDragYpr`.
    pub fn set_drag_ypr(&mut self, ypr: [f32; 3]) {
        self.drag_ypr = ypr;
    }

    /// `DragRotate(start)`: the mouse ray's point at 1000 projected by the
    /// interface's camera; strictly inside the screen box, the mouse's two
    /// angles in the box (yaw 90 to 270, pitch -180 to 0 from edge to
    /// edge). A drag's start keeps them; a step adds their change to the
    /// drag's angles (the yaw's mirrored while the pitch is past 180
    /// either way), wraps yaw and pitch into [-360, 360] and makes them
    /// the object's angles.
    pub fn drag_rotate(&mut self, ui: &Ui, start: bool) {
        let ray = ui.mouse_ray();
        let world = Vector::new(
            f(f64::from(ray.x) * 1000.0),
            f(f64::from(ray.y) * 1000.0),
            f(f64::from(ray.z) * 1000.0),
        );
        let (x, y) = ui
            .camera
            .project(world)
            .map_or((0.0, 0.0), |(x, y, _)| (x, y));
        let r = self.screen_rect;
        let left = r[0] as f32;
        let top = r[1] as f32;
        let inside =
            x > left && f64::from(r[2]) > f64::from(x) && y > top && f64::from(r[3]) > f64::from(y);
        if !inside {
            return;
        }
        let half_width = f(f64::from((r[2] - r[0]) as f32) * 0.5);
        let half_height = f(f64::from((r[3] - r[1]) as f32) * 0.5);
        let angles = [
            f(180.0
                - (f64::from(left) + f64::from(half_width) - f64::from(x))
                    / f64::from(half_width.abs())
                    * 90.0),
            f(-90.0
                - (f64::from(top) + f64::from(half_height) - f64::from(y))
                    / f64::from(half_height.abs())
                    * 90.0),
            0.0,
        ];
        if start {
            self.drag_last = angles;
            return;
        }
        let mut delta0 = f(f64::from(angles[0]) - f64::from(self.drag_last[0]));
        let delta1 = f(f64::from(angles[1]) - f64::from(self.drag_last[1]));
        let delta2 = -self.drag_last[2];
        if self.drag_ypr[1] > 180.0 || self.drag_ypr[1] < -180.0 {
            delta0 = -delta0;
        }
        let add = |a: f32, b: f32| f(f64::from(a) + f64::from(b));
        self.drag_ypr = [
            add(delta0, self.drag_ypr[0]),
            add(delta1, self.drag_ypr[1]),
            add(delta2, self.drag_ypr[2]),
        ];
        self.drag_last = angles;
        for angle in self.drag_ypr.iter_mut().take(2) {
            let mut value = *angle;
            while f64::from(value) < -360.0 {
                value = add(value, 360.0);
            }
            while f64::from(value) > 360.0 {
                value = add(value, -360.0);
            }
            *angle = value;
        }
        self.set_object_ypr(self.drag_ypr);
    }

    /// `Reset`'s part the draw reads: no instance (the hardpoints and the
    /// selection are the caller's).
    pub fn reset_instance(&mut self) {
        self.visuals = None;
        self.damage_parts.clear();
        self.ship = None;
        self.sel_instance = -1;
    }

    /// `LoadShip(ship, fixed, dp)`: `LoadEquipment(null)`, then the
    /// archetype's mesh (`DaArchetype`) with its companion's material
    /// files (`LoadMesh`), with the player's ship's damage when `dp`
    /// (`damage`).
    pub fn load_ship(
        &mut self,
        ui: &mut Ui,
        arch: u32,
        mesh: &[u8],
        materials: &[Vec<u8>],
        fixed_distance: bool,
        damage: Option<&crate::ship_damage::ShipDamage>,
    ) {
        self.equipment_shown = false;
        self.ship_arch_id = arch;
        self.load_mesh(ui, mesh, materials, fixed_distance, damage);
    }

    /// `LoadMesh(path, 0, fixed, dp)`: with a path, the holder released and
    /// the mesh loaded (`ClientMeshLoadFromPath`), framed (`SetInstance`),
    /// then moved by its sphere's centre taken into its frame
    /// (`TransposeTransform` of the centre less its position) with no
    /// turn. Whether an instance is shown.
    pub fn load_mesh(
        &mut self,
        ui: &mut Ui,
        path: &[u8],
        materials: &[Vec<u8>],
        fixed_distance: bool,
        damage: Option<&crate::ship_damage::ShipDamage>,
    ) -> bool {
        if !path.is_empty() {
            self.visuals = None;
            self.damage_parts.clear();
            self.ship = None;
            self.ship = ui
                .mesh_loader
                .as_mut()
                .and_then(|l| l.load_with_libraries(path, materials));
            // `GfShipApplyCollisionDamage` on the new instance, before it
            // is framed.
            if let Some(damage) = damage
                && let Some(loader) = ui.mesh_loader.as_mut()
                && let Some(scene) = loader.scene_handle()
            {
                let root = self
                    .ship
                    .as_ref()
                    .and_then(|s| s.engine_instance())
                    .map(neuron_core::scene::InstanceId::from_index);
                self.damage_parts =
                    crate::ship_damage::apply_collision_damage(&scene, root, damage, |mesh, m| {
                        let model = loader.load_with_libraries(mesh, m);
                        let child = model
                            .as_ref()
                            .and_then(|m| m.engine_instance())
                            .map(neuron_core::scene::InstanceId::from_index);
                        (child, model)
                    });
            }
            self.set_instance(fixed_distance);
            if let Some(ship) = self.ship.as_mut() {
                let (_, centre) = ship.extent(0);
                let framed = ship.transform();
                let delta = Vector::new(
                    f(f64::from(centre.x) - f64::from(framed.translation.x)),
                    f(f64::from(centre.y) - f64::from(framed.translation.y)),
                    f(f64::from(centre.z) - f64::from(framed.translation.z)),
                );
                let local = neuron_core::math::transpose_transform(&framed.rotation, delta);
                ship.set_transform(Transform::new(Matrix::IDENTITY, local));
            }
        }
        self.ship.is_some()
    }

    /// `LoadEquipment(list)`'s models: the last set dropped; then a new set
    /// on the ship's tree (`Populate`: its hardpoint summary, nothing
    /// attached) and each external item of `items` (archetype, hardpoint)
    /// on a hardpoint the summary has, in the list's order
    /// (`AttachAll`): the last hardpoint of the name, unless it holds a
    /// model already; its archetype recorded, then, with an attachment,
    /// its model loaded with the companion's material files
    /// (`MiscUtilLoadEngineInstance`) and joined to the ship's hardpoint:
    /// its `HP_child` connected to it (`ConnectHardpoints`), or a fixed
    /// joint at the hardpoint's frame (`CreateJoint`). The mountpoint
    /// markers, which the reference never draws, are not made (D1143).
    pub fn load_equipment_models(
        &mut self,
        ui: &mut Ui,
        items: &[(u32, Option<Vec<u8>>)],
        attachments: &super::ship_hardpoints::ShipAttachments,
    ) {
        self.visuals = None;
        let root = self
            .ship
            .as_ref()
            .and_then(|s| s.engine_instance())
            .map(neuron_core::scene::InstanceId::from_index);
        let Some(loader) = ui.mesh_loader.as_mut() else {
            return;
        };
        let Some(scene) = loader.scene_handle() else {
            return;
        };
        let mut summary = game_sim::object::bounds::HardpointSummary::default();
        scene.with_scene(|engine| summary.analyze_instance(engine, root));
        let count = summary.entries.len();
        let mut visuals = ShipViewVisuals {
            summary,
            models: (0..count).map(|_| None).collect(),
            arch_ids: vec![0; count],
        };
        for (arch, hardpoint) in items {
            let Some(hardpoint) = hardpoint else {
                continue;
            };
            let Some(index) = visuals.summary.find_name(hardpoint) else {
                continue;
            };
            if visuals.models[index].is_some() {
                continue;
            }
            visuals.arch_ids[index] = *arch;
            let Some(attachment) = attachments.get(arch) else {
                continue;
            };
            let model = loader.load_with_libraries(&attachment.mesh, &attachment.materials);
            let child = model
                .as_ref()
                .and_then(|m| m.engine_instance())
                .map(neuron_core::scene::InstanceId::from_index);
            let entry = &visuals.summary.entries[index];
            if attachment.hp_child.is_empty() {
                // A fixed joint (type 0) at the hardpoint's position
                // (dwords 4 to 6) and orientation (7 to 15).
                let mut payload = neuron_core::scene::JointPayload::zeroed(0);
                let position = entry.info.position();
                payload.0[4..7].copy_from_slice(&[
                    position.x.to_bits(),
                    position.y.to_bits(),
                    position.z.to_bits(),
                ]);
                for (word, value) in payload.0[7..16]
                    .iter_mut()
                    .zip(entry.info.orientation().to_words())
                {
                    *word = value.to_bits();
                }
                scene.create_joint(entry.instance, child, &payload);
            } else {
                scene.connect_hardpoints(
                    entry.instance,
                    neuron_core::hash::name_crc32(&entry.name),
                    child,
                    neuron_core::hash::name_crc32(&attachment.hp_child),
                );
            }
            visuals.models[index] = model;
        }
        self.visuals = Some(visuals);
    }

    /// `SetInstance(instance, fixed)`: the framed box (the root's sphere
    /// and every part's, in the instance's frame), its centre, the half of
    /// its wider span of x and z plus the length of the extent's centre
    /// (14 when fixed); the camera placed (`PlaceCamera(1)`) and the screen
    /// box emptied. Without an instance nothing is framed.
    pub fn set_instance(&mut self, fixed_distance: bool) {
        let Some(ship) = self.ship.as_ref() else {
            return;
        };
        let xform = ship.transform();
        let (radius, centre) = ship.extent(0);
        let world = neuron_core::math::transform_xform(&xform, centre);
        let local = neuron_core::math::inverse_transform(&xform, world);
        let mut min = [
            f(f64::from(local.x) - f64::from(radius)),
            f(f64::from(local.y) - f64::from(radius)),
            f(f64::from(local.z) - f64::from(radius)),
        ];
        let mut max = [
            f(f64::from(local.x) + f64::from(radius)),
            f(f64::from(local.y) + f64::from(radius)),
            f(f64::from(local.z) + f64::from(radius)),
        ];
        // `ExpandChildren(instance, xform, true)`: every part's sphere.
        for (r, c) in ship.part_spheres() {
            let l = neuron_core::math::inverse_transform(&xform, c);
            let low = [
                f(f64::from(l.x) - f64::from(r)),
                f(f64::from(l.y) - f64::from(r)),
                f(f64::from(l.z) - f64::from(r)),
            ];
            let high = [
                f(f64::from(l.x) + f64::from(r)),
                f(f64::from(l.y) + f64::from(r)),
                f(f64::from(l.z) + f64::from(r)),
            ];
            for i in 0..3 {
                if low[i] < min[i] {
                    min[i] = low[i];
                }
                if high[i] > max[i] {
                    max[i] = high[i];
                }
            }
        }
        self.center = [0, 1, 2].map(|i| f((f64::from(max[i]) + f64::from(min[i])) * 0.5));
        let span_x = f(f64::from(max[0]) - f64::from(min[0]));
        let span_z = f(f64::from(max[2]) - f64::from(min[2]));
        let half = f(f64::from(if span_x > span_z { span_x } else { span_z }) * 0.5);
        let (_, extent_centre) = ship.extent(0);
        let (ex, ey, ez) = (
            f64::from(extent_centre.x),
            f64::from(extent_centre.y),
            f64::from(extent_centre.z),
        );
        self.distance =
            f(f64::from(((ey * ey + ez * ez + ex * ex) as f32).sqrt()) + f64::from(half));
        if fixed_distance {
            self.distance = FIXED_DISTANCE;
        }
        self.place_camera(1);
        self.screen_rect = [0; 4];
    }

    /// `PlaceCamera(mode)`: the eye `Reach` back along the frame's third
    /// column from the focus (the box's centre through the instance's
    /// transform); `Reach` fits the distance into the field of view
    /// (`cot(fov * pi / 180) * distance`, at least 2), twice the distance
    /// below 1. Mode 1 turns the frame -pi/2 about its x axis first; mode 0
    /// takes it as it is; any other mode does nothing.
    pub fn place_camera(&mut self, mode: i32) {
        let Some(ship) = self.ship.as_ref() else {
            return;
        };
        let cot =
            1.0 / (f64::from(self.fov_y) * f64::from(std::f32::consts::PI) * (1.0 / 180.0)).tan();
        let reach = if self.distance < 1.0 {
            f(f64::from(self.distance) + f64::from(self.distance))
        } else {
            let scaled = cot * f64::from(self.distance);
            if scaled < 2.0 { 2.0 } else { f(scaled) }
        };
        let instance = ship.transform();
        let centre = Vector::new(self.center[0], self.center[1], self.center[2]);
        let mut eye = instance;
        match mode {
            1 => {
                // A float's pi/2 as a double.
                let angle = -f64::from(std::f32::consts::FRAC_PI_2);
                let (c, s) = (angle.cos(), angle.sin());
                for row in &mut eye.rotation.m {
                    let m1 = f64::from(row[1]);
                    let m2 = f64::from(row[2]);
                    row[1] = f(s * m2 + m1 * c);
                    row[2] = f(c * m2 - m1 * s);
                }
            }
            0 => {}
            _ => return,
        }
        let focus = neuron_core::math::transform_xform(&instance, centre);
        let back = [0, 1, 2].map(|r| f(f64::from(eye.rotation.m[r][2]) * f64::from(reach)));
        eye.translation = Vector::new(
            f(f64::from(focus.x) + f64::from(back[0])),
            f(f64::from(focus.y) + f64::from(back[1])),
            f(f64::from(focus.z) + f64::from(back[2])),
        );
        self.eye = Some(eye);
    }

    /// `ComputeScreenRect(where, set_camera)`: the corners `attach +
    /// offset + where -+ viewSize` projected by the Win3D camera and
    /// truncated; a negative coordinate empties the box. The camera takes
    /// the box and the planes 0.1 and 10000 in the draw
    /// ([`WindowFov::YBetweenViewports`]).
    pub fn compute_screen_rect(&mut self, ui: &Ui, at: Vector) {
        let base =
            [0, 1, 2].map(|i| f(f64::from(self.attach_pos[i]) + f64::from(self.view_offset[i])));
        let at = [at.x, at.y, at.z];
        let point = [0, 1, 2].map(|i| f(f64::from(base[i]) + f64::from(at[i])));
        let project = |corner: [f32; 3]| {
            ui.camera
                .project(Vector::new(corner[0], corner[1], corner[2]))
                .map_or((0.0, 0.0), |(x, y, _)| (x, y))
        };
        let low = [0, 1, 2].map(|i| f(f64::from(point[i]) - f64::from(self.view_size[i])));
        let (x0, y0) = project(low);
        let high = [0, 1, 2].map(|i| f(f64::from(point[i]) + f64::from(self.view_size[i])));
        let (x1, y1) = project(high);
        self.screen_rect = [
            trunc_to_i32(f64::from(x0)),
            trunc_to_i32(f64::from(y0)),
            trunc_to_i32(f64::from(x1)),
            trunc_to_i32(f64::from(y1)),
        ];
        if self.screen_rect.iter().any(|&v| v < 0) {
            self.screen_rect = [0; 4];
        }
    }

    /// `Update`'s turn: while `rot_speed` turns (any component's square
    /// not 0, a NaN included), the frame's step added to the turn so far
    /// and the instance oriented by `object_ypr` plus the turn; while no
    /// equipment is shown the hull is moved by half its long axis's
    /// offset (the axis whose extent is more than the other two together,
    /// through the renderer's box). Otherwise the fixed orientation.
    fn turn(&mut self, dt: f64) {
        let Some(ship) = self.ship.as_mut() else {
            return;
        };
        let r = self.rot_speed;
        let square = |v: f32| f64::from(v) * f64::from(v);
        if square(r[0]) == 0.0 && square(r[1]) == 0.0 && square(r[2]) == 0.0 {
            ship.set_orientation(self.object_orientation);
            return;
        }
        for i in 0..3 {
            let step = f(dt * f64::from(r[i]));
            self.rot_accum[i] = f(f64::from(step) + f64::from(self.rot_accum[i]));
        }
        let rad = |a: f32, b: f32| f((f64::from(a) + f64::from(b)) * f64::from(DEG_TO_RAD));
        let mut m = rotation_y(rad(self.object_ypr[0], self.rot_accum[0]));
        rotate_rows_12(&mut m, rad(self.rot_accum[1], self.object_ypr[1]));
        rotate_rows_01(&mut m, rad(self.rot_accum[2], self.object_ypr[2]));
        ship.set_orientation(m);
        if self.equipment_shown {
            return;
        }
        let Some(b) = ship.aabb() else {
            return;
        };
        let dx = f(f64::from(b[0]) - f64::from(b[1]));
        let dy = f(f64::from(b[2]) - f64::from(b[3]));
        let dz = f(f64::from(b[4]) - f64::from(b[5]));
        let (x, y, z) = (f64::from(dx), f64::from(dy), f64::from(dz));
        let axis = if dx > dy && dx > dz && (z + y) / (x + (z + y)) < 0.5 {
            [1.0, 0.0, 0.0]
        } else if dy > dx && dy > dz && (z + x) / ((z + y) + x) < 0.5 {
            [0.0, 1.0, 0.0]
        } else if dz > dx && dz > dy && (y + x) / ((z + y) + x) < 0.5 {
            [0.0, 0.0, 1.0]
        } else {
            return;
        };
        let (radius, centre) = ship.extent(0);
        let turned = Transform::new(m, centre);
        let along = Vector::new(
            f(f64::from(radius) * axis[0]),
            f(axis[1] * f64::from(radius)),
            f(axis[2] * f64::from(radius)),
        );
        let tip = neuron_core::math::transform_xform(&turned, along);
        let moved = Vector::new(
            f((f64::from(tip.x) - f64::from(centre.x)) * 0.5),
            f((f64::from(tip.y) - f64::from(centre.y)) * 0.5),
            f((f64::from(tip.z) - f64::from(centre.z)) * 0.5),
        );
        ship.set_transform(Transform::new(m, moved));
    }

    /// `Create`'s INI keys (each tested in turn; `viewSize` skips the
    /// `hardpoint` test, which the port leaves out with the hardpoint).
    fn read_ini(&mut self, ini: &mut neuron_core::ini::IniReader) {
        fn three(ini: &mut neuron_core::ini::IniReader) -> [f32; 3] {
            let y = ini.value_float(1) as f32;
            let x = ini.value_float(0) as f32;
            let z = ini.value_float(2) as f32;
            [x, y, z]
        }
        fn colour(ini: &mut neuron_core::ini::IniReader) -> [u8; 4] {
            // Components 2, 1, 0, then 3; each times 255 through ftol.
            let byte = |v: f32| neuron_core::num::trunc_to_i32(f64::from(v) * 255.0) as u8;
            let v2 = ini.value_float(2) as f32;
            let v1 = ini.value_float(1) as f32;
            let v0 = ini.value_float(0) as f32;
            let b3 = byte(ini.value_float(3) as f32);
            [byte(v0), byte(v1), byte(v2), b3]
        }
        while ini.read_value() {
            if ini.is_value(b"rot_speed") {
                self.rot_speed = three(ini);
            }
            if ini.is_value(b"offset") {
                self.view_offset = three(ini);
            }
            if ini.is_value(b"object_ypr") {
                self.object_ypr = three(ini);
                self.object_orientation = ypr_orientation(self.object_ypr);
            }
            if ini.is_value(b"viewSize") {
                self.view_size = three(ini);
            }
            if ini.is_value(b"show_rect") {
                let bit = if ini.value_float(0) as f32 != 0.0 {
                    4
                } else {
                    0
                };
                self.view_flags = (self.view_flags & !4) | bit;
            }
            if ini.is_value(b"show_wireframe") {
                let bit = if ini.value_float(0) as f32 != 0.0 {
                    8
                } else {
                    0
                };
                self.view_flags = (self.view_flags & !8) | bit;
            }
            if ini.is_value(b"rect_color") {
                self.rect_color = colour(ini);
            }
            if ini.is_value(b"wire_color") {
                self.wire_color = colour(ini);
            }
        }
    }
}

impl Widget for ShipViewControl {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&WinControl> {
        Some(&self.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut WinControl> {
        Some(&mut self.control)
    }
    /// `HitTest(ray)`: the ray's point at 1000 projected by the Win3D
    /// camera, strictly inside the screen box.
    fn hit_test(&mut self, ui: &mut Ui, _id: NodeId, ray: Vector) -> bool {
        let world = Vector::new(
            f(f64::from(ray.x) * 1000.0),
            f(f64::from(ray.y) * 1000.0),
            f(f64::from(ray.z) * 1000.0),
        );
        let (x, y) = ui
            .camera
            .project(world)
            .map_or((0.0, 0.0), |(x, y, _)| (x, y));
        let r = self.screen_rect.map(f64::from);
        let (x, y) = (f64::from(x), f64::from(y));
        r[0] < x && r[2] > x && r[1] < y && r[3] > y
    }
    /// Slot 5 is `Win3D`'s own copy of the position, not `WinControl`'s.
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        ui.base_set_position(id, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `ShipViewControl::Create`: `Win3D::Create`, then the INI keys.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        payload: &mut Payload<'_>,
    ) -> bool {
        let _ = ui.base_create(id, parent);
        if let Payload::Ini(ini) = payload {
            self.read_ini(ini);
        }
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `ShipViewControl::Update`: no child walk; the instance turned
    /// (`GetClientFrameTimeCapped`, the interface's frame time), then the
    /// screen box at the window's position.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        self.turn(ui.frame_time);
        let at = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        self.compute_screen_rect(ui, at);
    }
    /// `ShipViewControl::Draw`: the children; with an instance and a
    /// screen box, the light rig with its black ambient, the camera fitted
    /// to the box, the depth cleared (`ClearBuffers(2, ..)`), the depth
    /// test and write on with `LESSEQUAL`, the instance rendered with flags
    /// 0x300, the depth test off and `ALWAYS`, then the Win3D camera with
    /// the saved viewport and a white ambient without lights.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
        let Some(ship) = self.ship.as_deref() else {
            return;
        };
        if self.screen_rect == [0; 4] {
            return;
        }
        host.window_view(Some(WindowView {
            rect: self.screen_rect,
            z_near: Z_NEAR,
            z_far: Z_FAR,
            fov: WindowFov::YBetweenViewports(self.fov_y),
            eye: self.eye,
        }));
        host.apply_lights(self.ambient, &self.lights);
        host.clear_view_depth();
        if let Some(imm) = host.immediate() {
            imm.set_render_state(RS_ZENABLE, 1);
            imm.set_render_state(RS_ZFUNC, 4);
            imm.set_render_state(RS_ZWRITEENABLE, 1);
        }
        host.submit_mesh(
            ship,
            MeshPass::Render {
                flags: RENDER_FLAGS,
            },
        );
        if let Some(imm) = host.immediate() {
            imm.disable(CAP_DEPTH_TEST);
            imm.set_render_state(RS_ZENABLE, 0);
            imm.set_render_state(RS_ZFUNC, 8);
            imm.set_render_state(RS_ZWRITEENABLE, 0);
            imm.disable(CAP_DEPTH_TEST);
        }
        host.window_view(None);
        host.apply_lights([0xff; 3], &[]);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `ShipViewControl::SetProperty`: 0x19 (bit 3 from the low word) and
    /// 0x4c (the mode); anything else `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::Other(0x19, a, _) => {
                let bit = if a as u16 != 0 { 8 } else { 0 };
                self.view_flags = (self.view_flags & !8) | bit;
                0
            }
            Property::Other(0x4c, a, _) => {
                self.mode = a as i32;
                0
            }
            other => base::property(ui, id, self, other),
        }
    }
}

/// `WINFACTORY<ShipViewControl>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(ShipViewControl::default()));
}

/// `WinControl::CreateShipViewControl`: the control made under `parent`
/// through the factory, then `Init`.
pub fn create_ship_view_control(
    ui: &mut Ui,
    parent: NodeId,
    name: &[u8],
    init: &ShipViewInit,
) -> Option<NodeId> {
    let id = ui.create_by_class(Some(name), CLASS, Some(parent), &mut Payload::None)?;
    if let Some(w) = ui.widget_mut::<ShipViewControl>(id) {
        w.init(init);
    }
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::widescreen::Surface;

    /// The rig's lights: directional, their directions normalised and
    /// negated (the pipeline's Z negated again), white then twice
    /// {0x32, 0x46, 0x64}.
    #[test]
    fn the_rig_has_three_directional_lights() {
        let rig = light_rig();
        let keys: Vec<u64> = rig.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, LIGHT_KEYS);
        let first = rig[0].1;
        // {1, 1, -1} over sqrt(3), negated: {-a, -a, a}; Z negated: -a.
        let a = (1.0 / f64::from(3.0f32.sqrt())) as f32;
        assert_eq!(first.direction(), [-a, -a, -a]);
        assert_eq!(first.diffuse(), [1.0, 1.0, 1.0, 1.0]);
        let blue = rig[1].1.diffuse();
        assert_eq!(blue[2], f((f64::from(0x64u8)) * f64::from(1.0f32 / 255.0)));
        assert_eq!(first.0[0], 3, "D3DLIGHT_DIRECTIONAL");
    }

    #[test]
    fn a_zero_ypr_is_the_identity() {
        assert_eq!(ypr_orientation([0.0; 3]), Matrix::IDENTITY);
        let yaw = ypr_orientation([90.0, 0.0, 0.0]);
        assert!((yaw.m[0][2] - 1.0).abs() < 1e-6, "{yaw:?}");
    }

    /// The box comes from the Win3D camera; a corner off the left of the
    /// screen empties it, and the hit test is strictly inside it.
    #[test]
    fn the_screen_box_and_its_hit_test() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut view = ShipViewControl {
            view_offset: [0.0, 0.0, -1.0],
            view_size: [0.13, -0.147, 0.0],
            ..ShipViewControl::default()
        };
        view.compute_screen_rect(&ui, Vector::ZERO);
        let r = view.screen_rect;
        assert!(r[0] > 0 && r[2] > r[0] && r[1] > 0 && r[3] > r[1], "{r:?}");
        let id = ui.create_plain(None);
        let centre = ui.camera.mouse_ray((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
        assert!(view.hit_test(&mut ui, id, centre));
        let outside = ui.camera.mouse_ray(r[0] - 2, r[1]);
        assert!(!view.hit_test(&mut ui, id, outside));
        view.view_offset = [-5.0, 0.0, -1.0];
        view.compute_screen_rect(&ui, Vector::ZERO);
        assert_eq!(view.screen_rect, [0; 4]);
    }

    /// `DragRotate`: the start keeps the mouse's angles (yaw 180 and pitch
    /// -90 at the box's centre); a step to the box's right quarter turns
    /// the yaw by 45 degrees, wrapped into [-360, 360], and makes the drag's
    /// angles the object's; outside the box nothing changes.
    #[test]
    fn a_drag_turns_the_ship_by_the_mouse_s_angles() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut view = ShipViewControl {
            view_offset: [0.0, 0.0, -1.0],
            view_size: [0.13, -0.147, 0.0],
            ..ShipViewControl::default()
        };
        view.compute_screen_rect(&ui, Vector::ZERO);
        let r = view.screen_rect;
        let (cx, cy) = ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
        view.set_drag_ypr([350.0, -71.6442, 0.0]);
        ui.set_mouse_ray(ui.camera.mouse_ray(cx, cy));
        view.drag_rotate(&ui, true);
        assert!(
            (view.drag_last[0] - 180.0).abs() < 2.0,
            "{:?}",
            view.drag_last
        );
        assert!(
            (view.drag_last[1] + 90.0).abs() < 2.0,
            "{:?}",
            view.drag_last
        );
        assert_eq!(
            view.drag_ypr,
            [350.0, -71.6442, 0.0],
            "a start turns nothing"
        );
        let quarter = (r[2] - r[0]) / 4;
        ui.set_mouse_ray(ui.camera.mouse_ray(cx + quarter, cy));
        view.drag_rotate(&ui, false);
        let yaw = view.drag_ypr[0];
        assert!((yaw - 35.0).abs() < 2.0, "350 + 45 wrapped: {yaw}");
        assert_eq!(view.object_ypr, view.drag_ypr);
        assert_eq!(view.object_orientation, ypr_orientation(view.drag_ypr));
        let before = view.drag_ypr;
        ui.set_mouse_ray(ui.camera.mouse_ray(r[0] - 2, cy));
        view.drag_rotate(&ui, false);
        assert_eq!(view.drag_ypr, before, "outside the box");
    }

    /// `PlaceCamera` without an instance places nothing (the data test,
    /// `ship_view_data.rs`, frames a ship).
    #[test]
    fn no_instance_places_no_camera() {
        let mut view = ShipViewControl {
            distance: 14.0,
            ..ShipViewControl::default()
        };
        view.place_camera(1);
        assert!(view.eye.is_none());
    }
}
