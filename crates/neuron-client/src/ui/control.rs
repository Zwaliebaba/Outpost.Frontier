//! `WinControl` (`wincontrol_base.cpp`): the mesh-backed control every
//! NeuroNet control, scroll bar, rich-text window and most HUD panels
//! derive from.
//!
//! A control is a mesh (an engine instance of a `.cmp` or `.3db`) placed at
//! its position plus an offset, hit by the mouse ray through a box of half
//! extents (`mouse_size`) around the position plus a hit offset, with a
//! tooltip id, the mouse capture flag, a hardpoint of its parent's mesh it
//! attaches to, and a property switch (slot 42). `LoadIni` reads a
//! `[BaseFrame]` file and builds every further section through the factory
//! with the section name as the child's name.
//!
//! The engine instance is behind [`ControlMesh`] and the loader behind
//! [`MeshLoader`]: without a loader a control has no instance and takes the
//! reference's paths for that case (its position plus the offset). Drawing
//! the mesh belongs to the engine port.

use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Transform, Vector, inverse_transform};
use neuron_core::num::trunc_to_i32;

use super::message::{MSG_HIDE, MSG_SHOW, MouseButton};
use super::tree::{
    ACTIVE, DrawHost, NodeId, Payload, Property, ToolTipRequest, Ui, VISIBLE, Widget,
};

/// An engine instance of a control's mesh.
pub trait ControlMesh {
    /// The instance's 3x4 transform (`GetInstanceTransform`).
    fn transform(&self) -> Transform;
    /// `SetInstancePosition` and `UpdateInstance`.
    fn set_position(&mut self, position: Vector);
    /// `SetInstanceOrientation` and `UpdateInstance`.
    fn set_orientation(&mut self, orientation: Matrix);
    /// `SetInstanceMatrix` and `UpdateInstance`.
    fn set_transform(&mut self, transform: Transform);
    /// A hardpoint of the mesh's archetype by name: its orientation and
    /// position.
    fn hardpoint(&self, name: &[u8]) -> Option<Transform>;
    /// `GetInstancePosition` (`ClientMeshHolderGetPosition`).
    fn position(&self) -> Vector {
        self.transform().translation
    }
    /// `GetInstanceOrientation`.
    fn orientation(&self) -> Matrix {
        self.transform().rotation
    }
    /// `GetInstanceExtent(instance, flags)`: the bounding radius.
    fn radius(&self, _flags: u32) -> f32 {
        0.0
    }
    /// `GetInstanceExtent(instance, flags)`: the bounding radius and the
    /// sphere's centre in the instance's own frame.
    fn extent(&self, flags: u32) -> (f32, Vector) {
        (self.radius(flags), Vector::ZERO)
    }
    /// The instance tree's parts below the root, depth first in
    /// `GetRelatedInstance(instance, 1, ..)`'s order: each part's
    /// `GetInstanceExtent(part, 0)` radius and its centre moved through
    /// the part's transform (`FHudInstanceBounds::GetPartSphere`).
    fn part_spheres(&self) -> Vec<(f32, Vector)> {
        Vec::new()
    }
    /// `ClientMeshQueryAabb`: the archetype's six-float box from the
    /// renderer's `GetBounds(archetype, 1.0)` (x max, x min, y max, y min,
    /// z max, z min), `None` when the renderer writes none.
    fn aabb(&self) -> Option<[f32; 6]> {
        None
    }
    /// `SetInstanceOrientation` without `UpdateInstance`.
    fn put_orientation(&mut self, orientation: Matrix) {
        self.set_orientation(orientation);
    }
    /// `ClientMeshHolderSetPosition` without `UpdateInstance`.
    fn put_position(&mut self, position: Vector) {
        self.set_position(position);
    }
    /// The engine instance the holder owns (`+0x04`), for the draw host's
    /// submits; `None` for a mesh outside an engine.
    fn engine_instance(&self) -> Option<u32> {
        None
    }
    /// The holder's five floats (`+0x14`, `UserFloats`), which every
    /// instance of its tree has as its user data and the interface's
    /// materials read; `None` for a mesh outside an engine.
    fn user_floats(&self) -> Option<UserFloats> {
        None
    }
    /// `SetInstanceUserData(root, floats)`: the root instance reads another
    /// holder's floats.
    fn set_root_user_floats(&mut self, _floats: UserFloats) {}
}

/// A mesh holder's `UserFloats`: R, G, B, 1 and the alpha, shared by the
/// instances that have them as their user data.
pub type UserFloats = std::rc::Rc<std::cell::Cell<[f32; 5]>>;

/// Loads a control mesh (`ClientMeshLoadFromPath`); `None` when the path
/// gives no instance.
pub trait MeshLoader {
    fn load(&mut self, path: &[u8], material_path: &[u8]) -> Option<Box<dyn ControlMesh>>;
    /// The scene the loaded meshes live in, for the calls a control makes
    /// on its mesh's instance tree (`FEquipVisualSet`'s hardpoint summary,
    /// `ConnectHardpoints` and `CreateJoint` of an item's model under a
    /// ship's); `None` for a loader outside an engine.
    fn scene_handle(&self) -> Option<crate::engine::SceneHandle> {
        None
    }
    /// `ClientMeshLoadFromPath(path, 0)` with `libraries`' material files
    /// loaded first (a ship archetype's companion materials, which
    /// `ResolveMaterialEntryList` holds while the mesh loads).
    fn load_with_libraries(
        &mut self,
        path: &[u8],
        libraries: &[Vec<u8>],
    ) -> Option<Box<dyn ControlMesh>> {
        self.load(path, libraries.first().map_or(&[][..], Vec::as_slice))
    }
    /// `Win3DModelCachePreload(path, aux)`: the archetype loaded (or
    /// found) and its handle kept in the loader's model cache, so that a
    /// later [`MeshLoader::load`] of the path finds it without loading;
    /// false when the file gives no archetype. Nothing without a cache.
    fn preload(&mut self, path: &[u8], aux_path: &[u8]) -> bool {
        let _ = (path, aux_path);
        false
    }
    /// Loads the models a draw asked for, which the renderer it held kept
    /// from loading; the engine calls it before the interface's draw.
    fn load_late(&mut self) {}
    /// `MiscUtilLoadMaterialLibrary(path)`: the file's material library
    /// loaded as a group (`LoadFromFileSystem`), applied
    /// (`ApplyVerifyGroup`) and its textures resolved
    /// (`ResolveTexturesGroup(0)`); the group, -1 for none.
    fn load_material_group(&mut self, path: &[u8]) -> i32 {
        let _ = path;
        -1
    }
    /// `IMaterialLibrary::DeleteGroup(group)`.
    fn delete_material_group(&mut self, group: i32) {
        let _ = group;
    }
    /// The first material of the library's group 0 whose name starts with
    /// `prefix` (`_strnicmp` over the prefix's length): its string
    /// `Dt_name` parameter. `None` without such a material.
    fn material_texture_name(&mut self, prefix: &[u8]) -> Option<DtName> {
        let _ = prefix;
        None
    }
    /// The same material's string `Dt_name` parameters set to `name`
    /// (`SetParameterValue`), then `ApplyVerify`. `None` without such a
    /// material; else whether it had a string `Dt_name`.
    fn set_material_texture_name(&mut self, prefix: &[u8], name: Option<&[u8]>) -> Option<bool> {
        let _ = (prefix, name);
        None
    }
    /// `ITextureLib::FindTextureByCrc` of the name with a reference: the
    /// record, `None` on a miss.
    fn find_texture_record(&mut self, name: &[u8]) -> Option<usize> {
        let _ = name;
        None
    }
    /// `ITextureLib::ReleaseTextureRecord`.
    fn release_texture_record(&mut self, record: usize) {
        let _ = record;
    }
    /// `FSwappedMaterial::Swap`'s load: the texture `name` of the UTF file
    /// `utf_file` (`LoadTextureLibrary`); when that does not succeed, the
    /// file's whole texture library as a group (`LoadTextureGroup`), the
    /// record found and the group collected (`GarbageCollect`); else the
    /// record found. The record with a reference, `None` on a miss.
    fn load_swap_texture(&mut self, name: &[u8], utf_file: &[u8]) -> Option<usize> {
        let _ = (name, utf_file);
        None
    }
}

/// A material's `Dt_name` as [`MeshLoader::material_texture_name`] reads
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DtName {
    /// A string `Dt_name` with its text (`None` for a null string).
    Text(Option<Vec<u8>>),
    /// No string `Dt_name` parameter.
    Missing,
}

/// `SlabHitStrict`: the crossing of plane `a = 0` along the ray, strictly
/// in front and strictly inside the other two halves.
#[allow(clippy::too_many_arguments)]
fn slab_hit_strict(
    origin_a: f32,
    origin_b: f32,
    origin_c: f32,
    dir_a: f32,
    dir_b: f32,
    dir_c: f32,
    half_b: f32,
    half_c: f32,
) -> bool {
    if dir_a == 0.0 {
        return false;
    }
    let t = (-(f64::from(origin_a) / f64::from(dir_a))) as f32;
    if !(t > 0.0) {
        return false;
    }
    // `std::fabs(float)` takes its argument as a float.
    let b = (f64::from(origin_b) + f64::from(dir_b) * f64::from(t)) as f32;
    if !(b.abs() < half_b) {
        return false;
    }
    let c = (f64::from(origin_c) + f64::from(dir_c) * f64::from(t)) as f32;
    c.abs() < half_c
}

/// `Win3DRayHitsAabbHalfExtents`: whether the ray from the camera's origin
/// along `ray` crosses one of the three mid-planes of the box of `half`
/// extents placed by `transform`, strictly inside the box's other two
/// extents. All-zero extents never hit.
#[must_use]
pub fn ray_hits_box(half: Vector, transform: &Transform, ray: Vector) -> bool {
    if half.x == 0.0 && half.y == 0.0 && half.z == 0.0 {
        return false;
    }
    let out = inverse_transform(transform, ray);
    let t = transform.translation;
    let add = |a: f32, b: f32| (f64::from(a) + f64::from(b)) as f32;
    let dir = [add(out.x, t.x), add(out.y, t.y), add(out.z, t.z)];
    let origin = [-t.x, -t.y, -t.z];
    slab_hit_strict(
        origin[0], origin[1], origin[2], dir[0], dir[1], dir[2], half.y, half.z,
    ) || slab_hit_strict(
        origin[1], origin[0], origin[2], dir[1], dir[0], dir[2], half.x, half.z,
    ) || slab_hit_strict(
        origin[2], origin[0], origin[1], dir[2], dir[0], dir[1], half.x, half.y,
    )
}

fn add3(a: Vector, b: Vector) -> Vector {
    let add = |x: f32, y: f32| (f64::from(x) + f64::from(y)) as f32;
    Vector::new(add(a.x, b.x), add(a.y, b.y), add(a.z, b.z))
}

/// The `WinControl` part of a control.
pub struct WinControl {
    pub mesh: Option<Box<dyn ControlMesh>>,
    /// `+0xa8` "offset": added to the position for the mesh and the hit box.
    pub offset: Vector,
    /// `+0xb4` "mouse_size".
    pub half_extents: Vector,
    /// `+0xc0`.
    pub hit_offset: Vector,
    /// `+0xcc` "tooltip".
    pub tooltip_ids: i32,
    /// `+0xd0`.
    pub mesh_path: Vec<u8>,
    /// `+0x1d0`: the parent's hardpoint the control attaches to.
    pub hardpoint: Vec<u8>,
    /// `+0x2d0`: the control holds the mouse.
    pub captured: bool,
    /// `+0x2d1` "no_z_enable".
    pub no_z_enable: bool,
    /// `+0x2d2` (property 9).
    pub field_2d2: bool,
    /// `+0x2d3`: the hit box ignores the mesh's orientation.
    pub identity_hit_orientation: bool,
    /// `+0x2d4`: a rest offset HUD panels park here.
    pub home_offset: Vector,
    /// `+0x2e0`: {0, 0, 10000} from the constructor.
    pub field_2e0: Vector,
    /// `+0x2f4` bit 0: the mesh position includes the offset.
    pub position_includes_offset: bool,
    pub attach_orientation: Matrix,
    pub attach_position: Vector,
    pub attached: bool,
    /// The window's own slot 36 (`NnTrade::GetHardpointTransform`): its
    /// hardpoints lie at depth 0, and one the mesh lacks is the identity
    /// without the offset.
    pub flat_hardpoints: bool,
}

impl Default for WinControl {
    fn default() -> Self {
        WinControl::new()
    }
}

impl std::fmt::Debug for WinControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WinControl")
            .field("has_mesh", &self.mesh.is_some())
            .field("offset", &self.offset)
            .field("half_extents", &self.half_extents)
            .field("tooltip_ids", &self.tooltip_ids)
            .field("captured", &self.captured)
            .finish_non_exhaustive()
    }
}

impl WinControl {
    /// The constructor's values.
    #[must_use]
    pub fn new() -> WinControl {
        WinControl {
            mesh: None,
            offset: Vector::ZERO,
            half_extents: Vector::ZERO,
            hit_offset: Vector::ZERO,
            tooltip_ids: 0,
            mesh_path: Vec::new(),
            hardpoint: Vec::new(),
            captured: false,
            no_z_enable: false,
            field_2d2: false,
            identity_hit_orientation: true,
            home_offset: Vector::ZERO,
            field_2e0: Vector::new(0.0, 0.0, 10000.0),
            position_includes_offset: true,
            attach_orientation: Matrix::IDENTITY,
            attach_position: Vector::ZERO,
            attached: false,
            flat_hardpoints: false,
        }
    }

    /// The mesh position for a control position (`+0x2f4` bit 0).
    fn placed(&self, position: Vector) -> Vector {
        if self.position_includes_offset {
            add3(self.offset, position)
        } else {
            position
        }
    }

    /// The hit box transform of `HitTest`: the instance's transform, or the
    /// position plus the offset; plus the hit offset; identity orientation
    /// when `+0x2d3` is set.
    #[must_use]
    pub fn hit_transform(&self, position: Vector) -> Transform {
        let mut transform = Transform::IDENTITY;
        match &self.mesh {
            Some(mesh) => transform = mesh.transform(),
            None => transform.translation = add3(position, self.offset),
        }
        transform.translation = add3(transform.translation, self.hit_offset);
        if self.identity_hit_orientation {
            transform.rotation = Matrix::IDENTITY;
        }
        transform
    }
}

fn node_position(ui: &Ui, id: NodeId) -> Vector {
    ui.node(id).map_or(Vector::ZERO, |n| n.position)
}

fn control(ui: &mut Ui, id: NodeId) -> Option<&mut WinControl> {
    ui.win_control_mut(id)
}

/// The `WinControl` bodies, for widgets embedding a [`WinControl`] (they
/// stand for the base-class calls of the reference's overrides). Each takes
/// the control out of the tree only while it reads or writes it.
pub mod base {
    use super::*;

    /// `WinControl::HitTest`: the ray against the hit box; on a hit the
    /// parent `WinControl` hears property 0x25, then 0x4F when a tooltip id
    /// is set, and unless it answered non-zero an active, visible control
    /// with a tooltip asks for it (slot 34, [`show_tooltip`]).
    pub fn hit_test(ui: &mut Ui, id: NodeId, this: &WinControl, ray: Vector) -> bool {
        hit_test_with(ui, id, this, ray, |ui| show_tooltip(ui, id, this))
    }

    /// `WinControl::ShowToolTip`: a hover record keyed by the control
    /// (divergence D436) showing its tooltip id, not live, fed to the
    /// tooltip; the request is also kept for the game.
    pub fn show_tooltip(ui: &mut Ui, id: NodeId, this: &WinControl) {
        ui.request_tooltip(ToolTipRequest {
            owner: id,
            ids: this.tooltip_ids,
        });
        let hover = crate::ui::services::ToolTipHover {
            key: crate::ui::services::HoverKey::Object(id),
            ids_alt: this.tooltip_ids,
            ..Default::default()
        };
        ui.feed_tooltip_hover(&hover);
    }

    /// [`hit_test`] with the control's own slot 34.
    pub fn hit_test_with(
        ui: &mut Ui,
        id: NodeId,
        this: &WinControl,
        ray: Vector,
        show_tooltip: impl FnOnce(&mut Ui),
    ) -> bool {
        let transform = this.hit_transform(node_position(ui, id));
        if !ray_hits_box(this.half_extents, &transform, ray) {
            return false;
        }
        if let Some(parent) = ui.parent(id)
            && ui.win_control(parent).is_some()
        {
            ui.property(parent, Property::ChildHit(id));
            if this.tooltip_ids == 0 {
                return true;
            }
            if ui.property(parent, Property::ChildToolTip(id)) != 0 {
                return true;
            }
        }
        let flags = ui.node(id).map_or(0, |n| n.flags);
        if this.tooltip_ids != 0 && flags & ACTIVE != 0 && flags & VISIBLE != 0 {
            show_tooltip(ui);
        }
        true
    }

    /// `WinControl::SetPosition`: stored, the mesh moved, every child moved
    /// to the new position.
    pub fn set_position(ui: &mut Ui, id: NodeId, this: &mut WinControl, position: Vector) {
        ui.base_set_position(id, position);
        let placed = this.placed(position);
        if let Some(mesh) = this.mesh.as_mut() {
            mesh.set_position(placed);
        }
        for child in ui.children(id) {
            ui.set_position(child, position);
        }
    }

    /// `WinControl::SetOrientation`.
    pub fn set_orientation(ui: &mut Ui, id: NodeId, this: &mut WinControl, orientation: Matrix) {
        ui.base_set_orientation(id, orientation);
        if let Some(mesh) = this.mesh.as_mut() {
            mesh.set_orientation(orientation);
        }
        for child in ui.children(id) {
            ui.set_orientation(child, orientation);
        }
    }

    /// `WinControl::Destroy`: the mesh released, every child destroyed and
    /// deleted, then `Win3D::Destroy`.
    pub fn destroy(ui: &mut Ui, id: NodeId, this: &mut WinControl) {
        this.mesh = None;
        for child in ui.children(id) {
            ui.destroy(child);
            ui.delete(child);
        }
        ui.base_destroy(id);
    }

    /// `~WinControl`: the capture released, then as `Destroy`.
    pub fn on_delete(ui: &mut Ui, id: NodeId, this: &mut WinControl) {
        if this.captured {
            this.captured = false;
            ui.remove_capture(id);
        }
        destroy(ui, id, this);
    }

    fn captured(w: &dyn Widget) -> bool {
        w.win_control().is_some_and(|c| c.captured)
    }

    /// `WinControl::MouseEvent`: a capturing control takes every left
    /// button event; otherwise the event is taken when the mouse ray hits
    /// (slot 4).
    pub fn mouse_event(ui: &mut Ui, id: NodeId, w: &mut dyn Widget, event: MouseButton) -> bool {
        if captured(w) && event.field0() == -1 {
            return true;
        }
        let ray = ui.mouse_ray();
        w.hit_test(ui, id, ray)
    }

    /// `WinControl::Slot23`: 0xEF01 moves the control to its parent (slot
    /// 5) and shows it, 0xEF02 hides it.
    pub fn broadcast(ui: &mut Ui, id: NodeId, w: &mut dyn Widget, msg: u32) -> bool {
        match msg {
            MSG_SHOW => {
                if let Some(parent) = ui.parent(id) {
                    let position = node_position(ui, parent);
                    w.set_position(ui, id, position);
                }
                if let Some(n) = ui.node_mut(id) {
                    n.flags |= ACTIVE | VISIBLE;
                }
                true
            }
            MSG_HIDE => {
                if let Some(n) = ui.node_mut(id) {
                    n.flags &= !(ACTIVE | VISIBLE);
                }
                true
            }
            _ => false,
        }
    }

    /// `WinControl::DrawStaticMesh`: with "DRAW STATIC CONTROLS" (option
    /// 0x15) on and a mesh, the mesh submitted between two depth-test
    /// disables, its holder tinted with the HUD chrome colour, without front
    /// culling, at scale 1.
    pub fn draw_static_mesh(this: &WinControl, host: &mut dyn DrawHost) {
        use crate::ui::immediate::capability;
        if host.game_option(crate::ui::controls::text_control::OPT_STATIC_CONTROLS) == 0 {
            return;
        }
        let Some(mesh) = this.mesh.as_deref() else {
            return;
        };
        if let Some(imm) = host.immediate() {
            imm.disable(capability::DEPTH_TEST);
        }
        host.submit_mesh(
            mesh,
            crate::ui::tree::MeshPass::Body {
                tint: crate::ui::pulse::HUD_CHROME_RGBA,
                front_cull: false,
                scale: 1.0,
            },
        );
        if let Some(imm) = host.immediate() {
            imm.disable(capability::DEPTH_TEST);
        }
    }

    /// `WinControl::Draw` (`wincontrol_base.cpp:249`): the control's own
    /// mesh ([`draw_static_mesh`]), then the children sorted
    /// (`Win3DDrawChildren`); its slot 39 is empty in `WinControl`. For a
    /// window whose `Create` gives itself a frame mesh (`SetMesh`) and
    /// whose `Draw` ends in `WinControl::Draw`, this draws the frame under
    /// the children.
    pub fn draw(ui: &mut Ui, id: NodeId, this: &WinControl, host: &mut dyn DrawHost) {
        draw_static_mesh(this, host);
        ui.draw_children(id, host);
    }

    /// `WinControl::CaptureMouse`.
    pub fn capture_mouse(ui: &mut Ui, id: NodeId, this: &mut WinControl) {
        if !this.captured {
            this.captured = true;
            ui.push_capture(id);
        }
    }

    /// `WinControl::ReleaseMouse`.
    pub fn release_mouse(ui: &mut Ui, id: NodeId, this: &mut WinControl) {
        if this.captured {
            this.captured = false;
            ui.remove_capture(id);
        }
    }

    /// `WinControl::SetOffset`: every child control hears the change
    /// (`AddAttachOffset`), then the control is placed (slot 5) at its
    /// parent's position (or its own).
    pub fn set_offset(ui: &mut Ui, id: NodeId, w: &mut dyn Widget, offset: Vector) {
        let Some(this) = w.win_control_mut() else {
            return;
        };
        let sub = |a: f32, b: f32| (f64::from(a) - f64::from(b)) as f32;
        let delta = Vector::new(
            sub(offset.x, this.offset.x),
            sub(offset.y, this.offset.y),
            sub(offset.z, this.offset.z),
        );
        this.offset = offset;
        for child in ui.children(id) {
            if let Some(c) = control(ui, child) {
                c.add_attach_offset(delta);
            }
        }
        let position = match ui.parent(id) {
            Some(parent) => node_position(ui, parent),
            None => node_position(ui, id),
        };
        w.set_position(ui, id, position);
    }

    /// `WinControl::SetMesh`: a different path loads a new instance, placed
    /// at the position plus the offset; then `RefreshAttachment`.
    ///
    /// Returns whether the attachment was refreshed (a different path).
    pub fn set_mesh(
        ui: &mut Ui,
        id: NodeId,
        this: &mut WinControl,
        path: &[u8],
        material_path: &[u8],
    ) -> bool {
        if this.mesh.is_some() && neuron_core::hash::eq_ignore_case(&this.mesh_path, path) {
            return false;
        }
        this.mesh_path = path.to_vec();
        this.mesh = None;
        if !path.is_empty()
            && let Some(loader) = ui.mesh_loader.as_mut()
        {
            this.mesh = loader.load(path, material_path);
        }
        let position = node_position(ui, id);
        if let Some(mesh) = this.mesh.as_mut() {
            mesh.set_transform(Transform::new(
                Matrix::IDENTITY,
                add3(this.offset, position),
            ));
        }
        refresh_attachment(ui, id, this);
        true
    }

    /// `WinControl::RefreshAttachment`: the children first, then this
    /// control's attachment to its parent's hardpoint, then the parent
    /// placed at its own position.
    pub fn refresh_attachment(ui: &mut Ui, id: NodeId, this: &mut WinControl) {
        for child in ui.children(id) {
            ui.with_widget(child, (), |w, ui| {
                if let Some(c) = w.win_control_mut() {
                    refresh_attachment(ui, child, c);
                }
            });
        }
        let Some(parent) = ui.parent(id) else { return };
        this.attach_orientation = Matrix::IDENTITY;
        this.attach_position = Vector::ZERO;
        let hardpoint = this.hardpoint.clone();
        if let Some(p) = ui.win_control(parent) {
            let (found, transform) = p.hardpoint_transform(&hardpoint);
            this.attach_orientation = transform.rotation;
            this.attach_position = transform.translation;
            this.attached = found;
        }
        let position = node_position(ui, parent);
        ui.set_position(parent, position);
    }

    /// `WinControl::SetHiddenWithChildren`: every child control hears
    /// property 1, then this control is hidden or shown.
    pub fn set_hidden_with_children(ui: &mut Ui, id: NodeId, hide: bool) {
        for child in ui.children(id) {
            if ui.win_control(child).is_some() {
                ui.property(child, Property::Hidden(hide));
            }
        }
        if let Some(n) = ui.node_mut(id) {
            if hide {
                n.flags &= !(ACTIVE | VISIBLE);
            } else {
                n.flags |= ACTIVE | VISIBLE;
            }
        }
    }

    /// `WinControl::SetProperty`, messages 1 to 11.
    pub fn property(ui: &mut Ui, id: NodeId, w: &mut dyn Widget, property: Property<'_>) -> isize {
        if let Property::Position(position) = property {
            w.set_position(ui, id, position);
            return 1;
        }
        let Some(this) = w.win_control_mut() else {
            return 0;
        };
        match property {
            Property::Hidden(hide) => {
                if let Some(n) = ui.node_mut(id) {
                    if hide {
                        n.flags &= !(ACTIVE | VISIBLE);
                    } else {
                        n.flags |= ACTIVE | VISIBLE;
                    }
                }
                1
            }
            Property::Inactive(inactive) => {
                if let Some(n) = ui.node_mut(id) {
                    n.flags = (n.flags & !ACTIVE) | u8::from(!inactive);
                }
                1
            }
            Property::ToolTip(ids) => {
                this.tooltip_ids = ids;
                1
            }
            Property::Mesh(path, material) => {
                let _ = set_mesh(ui, id, this, path, material);
                1
            }
            Property::Position(_) => 1,
            Property::Offset(offset) => {
                this.offset = offset;
                let placed = this.placed(node_position(ui, id));
                if let Some(mesh) = this.mesh.as_mut() {
                    mesh.set_position(placed);
                }
                0
            }
            Property::GetOffset(out) => {
                *out = this.offset;
                0
            }
            Property::InstanceOrientation(orientation) => {
                let position = add3(node_position(ui, id), this.offset);
                if let Some(mesh) = this.mesh.as_mut() {
                    mesh.set_transform(Transform::new(orientation, position));
                }
                1
            }
            Property::Field2d2(value) => {
                this.field_2d2 = value;
                1
            }
            Property::Instance => isize::from(this.mesh.is_some()),
            Property::GetMeshPath(out, len) => {
                // strncpy: the path cut at `len`, padded with NULs.
                let mut bytes = this.mesh_path.clone();
                bytes.resize(len, 0);
                *out = bytes;
                0
            }
            Property::ChildHit(_)
            | Property::ChildToolTip(_)
            | Property::ChildButtonUp(_)
            | Property::ScrollRange(..)
            | Property::ScrollValue(_)
            | Property::GetScrollValue
            | Property::ScrollChanged(..)
            | Property::FromChild { .. }
            | Property::EditText { .. }
            | Property::SetText(_)
            | Property::Colour(..)
            | Property::Colours(..)
            | Property::GetCommand(_)
            | Property::GetToggleState(_)
            | Property::ToggleSounds(..)
            | Property::Other(..) => 0,
        }
    }

    /// The `[BaseFrame]` part of `WinControl::LoadIni`: false when the file
    /// has no such section (the load then ends).
    pub fn load_base_frame(
        ui: &mut Ui,
        id: NodeId,
        this: &mut WinControl,
        ini: &mut IniReader,
    ) -> bool {
        if !ini.find_header(b"BaseFrame") || !ini.is_header(b"BaseFrame") {
            return false;
        }
        while ini.read_value() {
            if ini.is_value(b"behavior") || ini.is_value(b"subcontrol") {
                continue;
            }
            if ini.is_value(b"mesh") {
                let path = ini.value_string();
                let _ = set_mesh(ui, id, this, &path, b"");
                continue;
            }
            if ini.is_value(b"offset") {
                let y = ini.value_float(1) as f32;
                let x = ini.value_float(0) as f32;
                let z = ini.value_float(2) as f32;
                this.offset = Vector::new(x, y, z);
                let position = add3(this.offset, node_position(ui, id));
                if let Some(mesh) = this.mesh.as_mut() {
                    mesh.set_position(position);
                }
                continue;
            }
            if ini.is_value(b"mouse_size") {
                let y = ini.value_float(1) as f32;
                let x = ini.value_float(0) as f32;
                let z = ini.value_float(2) as f32;
                this.half_extents = Vector::new(x, y, z);
                continue;
            }
            if ini.is_value(b"no_z_enable") {
                this.no_z_enable = ini.value_float(0) != 0.0;
                continue;
            }
            if ini.is_value(b"z_order") {
                let layer = trunc_to_i32(ini.value_float(0)).cast_unsigned();
                if let Some(n) = ui.node_mut(id) {
                    n.draw_layer = layer;
                }
                continue;
            }
            if ini.is_value(b"tooltip") {
                this.tooltip_ids = trunc_to_i32(ini.value_float(0));
            }
        }
        true
    }

    /// The children part of `WinControl::LoadIni`: every section after
    /// `[BaseFrame]` with a `class_name`, built through the factory under
    /// `id` and named after the section.
    pub fn load_children(ui: &mut Ui, id: NodeId, ini: &mut IniReader) {
        while ini.read_header() {
            let section = ini.header();
            while ini.read_value() {
                if ini.is_value(b"class_name") {
                    let class = ini.value_string();
                    ui.create_by_class(
                        Some(&section),
                        &class,
                        Some(id),
                        &mut Payload::Ini(&mut *ini),
                    );
                    break;
                }
            }
        }
    }
}

impl WinControl {
    /// `WinControl::GetHardpointTransform`: the hardpoint of the mesh with
    /// the offset added, or identity at the offset (false).
    #[must_use]
    /// `WinControlHalfExtentsFromMesh`: the half extents from the mesh's box
    /// (`{box[0], box[2], 0}`); false, and the extents kept, without a mesh.
    ///
    /// The reference answers true for any instance and reads whatever the
    /// renderer left in its uncleared box; the port keeps the extents when
    /// the renderer writes no box (divergence D1101).
    pub fn half_extents_from_mesh(&mut self) -> bool {
        let Some(b) = self.mesh.as_ref().and_then(|m| m.aabb()) else {
            return false;
        };
        self.half_extents = Vector::new(b[0], b[2], 0.0);
        true
    }

    pub fn hardpoint_transform(&self, name: &[u8]) -> (bool, Transform) {
        if let Some(found) = self.mesh.as_ref().and_then(|m| m.hardpoint(name)) {
            let mut t = found;
            t.translation = add3(self.offset, t.translation);
            if self.flat_hardpoints {
                t.translation.z = 0.0;
            }
            return (true, t);
        }
        if self.flat_hardpoints {
            return (false, Transform::IDENTITY);
        }
        (
            false,
            Transform::new(Matrix::IDENTITY, add3(self.offset, Vector::ZERO)),
        )
    }

    /// `WinControl::AddAttachOffset`.
    pub fn add_attach_offset(&mut self, delta: Vector) {
        self.attach_position = add3(self.attach_position, delta);
    }

    /// `WinControl::GetAttachOrientation`: the attach orientation while
    /// attached to a `WinControl` parent (also one whose method runs), else
    /// identity.
    #[must_use]
    pub fn attach_orientation(&self, ui: &Ui, id: NodeId) -> Matrix {
        match ui.parent(id) {
            Some(p) if self.attached && ui.is_win_control(p) => self.attach_orientation,
            _ => Matrix::IDENTITY,
        }
    }

    /// `WinControl::GetAttachPosition`.
    #[must_use]
    pub fn attach_position(&self, ui: &Ui, id: NodeId) -> Vector {
        match ui.parent(id) {
            Some(p) if self.attached && ui.is_win_control(p) => self.attach_position,
            _ => Vector::ZERO,
        }
    }
}

/// `WinControl::FindChild`: the first child whose name equals `name`
/// (case-sensitive), if it is a control.
#[must_use]
pub fn find_child(ui: &Ui, id: NodeId, name: &[u8]) -> Option<NodeId> {
    let child = ui
        .children(id)
        .into_iter()
        .find(|&c| ui.node(c).is_some_and(|n| n.name() == name))?;
    ui.win_control(child).map(|_| child)
}

/// The "WinControl" factory product: a bare control.
#[derive(Debug, Default)]
pub struct PlainControl {
    pub control: WinControl,
}

impl Widget for PlainControl {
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
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        base::property(ui, id, self, property)
    }
}

/// `WinControl::LoadIni` into the control `id` (slot 28): the
/// `[BaseFrame]` keys, then every further section with a `class_name` built
/// through the factory as a child named after the section, the reader
/// handed to its `Create`, then [`Ui::ini_loaded`]. The keys are read with
/// the control's widget out of its node and the children are built with it
/// back, so that a child's `Create` finds its parent's control (its offset
/// and hardpoints), as in the reference. A control whose method runs calls
/// this through [`Ui::lend`].
pub fn load_ini(ui: &mut Ui, id: NodeId, ini: &mut IniReader) {
    let found = ui.with_widget(id, false, |w, ui| {
        w.win_control_mut()
            .is_some_and(|c| base::load_base_frame(ui, id, c, ini))
    });
    if found {
        base::load_children(ui, id, ini);
        let name = ini.file_name().to_vec();
        ui.notify_ini_loaded(id, &name);
    }
}

/// The position a `WinControl` parent's slot 5 hands this control when the
/// control's own method places the parent (`RefreshAttachment`, the tail
/// of `Create`): the reference's call reaches the control again, which a
/// widget taken out of its node cannot take (divergence D347), so the
/// controls make that call themselves with this position.
#[must_use]
pub fn parent_slot5_position(ui: &Ui, id: NodeId) -> Option<Vector> {
    let p = ui.parent(id)?;
    ui.win_control(p)?;
    Some(ui.node(p)?.position)
}

/// The parent notification the controls spell out (`TellParent`): with a
/// `WinControl` parent, its slot 42 with `(msg, this, value)`; 0 without
/// one.
pub fn tell_parent(ui: &mut Ui, id: NodeId, msg: i32, value: i32) -> isize {
    let Some(parent) = ui.parent(id) else {
        return 0;
    };
    if ui.win_control(parent).is_none() {
        return 0;
    }
    ui.property(
        parent,
        Property::FromChild {
            msg,
            from: id,
            value,
        },
    )
}

/// The cursor's ray as the controls build it inline from the software
/// cursor through the Win3D camera: `(c - centre) / scale * near` on the
/// near plane, turned by the camera's orientation, normalised by
/// `1 / sqrt`.
#[must_use]
pub fn cursor_ray_inline(ui: &Ui) -> Vector {
    let cam = &ui.camera;
    let (cx, cy) = ui.cursor;
    let near = Vector::new(
        ((f64::from(cx) - f64::from(cam.screen_center_x)) / f64::from(cam.x_scale)
            * f64::from(cam.z_near)) as f32,
        ((f64::from(cy) - f64::from(cam.screen_center_y)) / f64::from(cam.y_scale)
            * f64::from(cam.z_near)) as f32,
        -cam.z_near,
    );
    normalise_ray(neuron_core::math::transform_matrix(&cam.world, near))
}

/// The cursor's ray through `Win3DScreenToNearPlane` (the pixel as a
/// float), turned by the camera's orientation, normalised by `1 / sqrt`.
#[must_use]
pub fn cursor_ray_near_plane(ui: &Ui) -> Vector {
    let cam = &ui.camera;
    let (cx, cy) = ui.cursor;
    let near = cam.screen_to_near_plane(cx as f32, cy as f32);
    normalise_ray(neuron_core::math::transform_matrix(&cam.world, near))
}

/// `1 / sqrt(x x + y y + z z)` kept unrounded, each product stored.
#[must_use]
pub fn normalise_ray(v: Vector) -> Vector {
    let (x, y, z) = (f64::from(v.x), f64::from(v.y), f64::from(v.z));
    let inv = 1.0 / (x * x + y * y + z * z).sqrt();
    Vector::new((x * inv) as f32, (y * inv) as f32, (z * inv) as f32)
}
