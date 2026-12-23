//! The interface's control meshes through the engine (`ClientMeshLoadFromPath`
//! of `client_mesh_load.cpp` and the mesh holder's instance calls): a
//! `.cmp` or `.3db` file of the data becomes a scene archetype (its
//! libraries loaded first, as [`super::Engine::create_model`] loads them)
//! and an instance tree the control owns; the engine's UI draw submits it
//! through the render manager (`engine::ui_host`). Every instance of the
//! tree has the holder's five floats as its user data
//! (`CompoundInstanceAnalyze` with `SetInstanceUserData`), which the body
//! passes tint and the interface's materials read.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use neuron_core::diag::{self, DumpFlags};
use neuron_core::hash::name_crc32;
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::scene::{ArchetypeId, Hardpoints, InstanceId};
use neuron_core::vfs::{FsDesc, Host, UtfFileSystem};

use crate::render::ff::device::Backend;
use crate::render::material::MaterialId;
use crate::render::mesh::vmesh::SharedRegistry;
use crate::render::stack::UserFloatTable;
use crate::ui::control::{ControlMesh, DtName, MeshLoader, UserFloats};

use super::instances::{
    MaterialEntry, SharedMaterialCache, release_entry, release_retired, resolve_entry, retire,
};
use super::{RenderSide, SharedLinks, SharedScene, apply_extents};

/// [`MeshLoader`] over the engine's scene, render side and data.
pub struct EngineMeshLoader<B: Backend + 'static> {
    pub(super) data: Host,
    pub(super) registry: SharedRegistry,
    pub(super) render: Rc<RefCell<RenderSide<B>>>,
    pub(super) scene: SharedScene,
    pub(super) links: SharedLinks,
    /// The engine's material cache, whose entries the meshes hold.
    pub(super) material_cache: SharedMaterialCache,
    /// The meshes made so far.
    pub(super) made: Rc<std::cell::Cell<usize>>,
    /// The render stack's user-float table (`SetInstanceUserData`), held
    /// so that a load does not borrow the render side, which the
    /// interface's draw holds.
    pub(super) user_floats: UserFloatTable,
    /// `G_Win3DModelCache`: the archetype handles the preloads keep.
    pub(super) cache: Vec<ArchetypeId>,
    /// The animation system, which [`MeshLoader::scene_handle`]'s handle
    /// carries with the scene.
    pub(super) animation: super::scene_host::SharedAnimation,
    /// The models a draw asked for.
    pub(super) late: SharedLateModels,
}

/// Models asked for while the interface's draw held the render side, which
/// a load needs. The reference's device loads them there; here each is
/// loaded before the next frame's interface draw, so its control gets it by
/// asking again. A control that asks in its draw is a mistake of the port,
/// which the log names.
#[derive(Default)]
pub(super) struct LateModels {
    /// The path and the material path of each, until it is loaded.
    waiting: Vec<(Vec<u8>, Vec<u8>)>,
    /// How many were asked for in all.
    pub(super) asked: usize,
}

/// The late models, shared by the engine and its loader.
pub(super) type SharedLateModels = Rc<RefCell<LateModels>>;

impl<B: Backend + 'static> EngineMeshLoader<B> {
    /// Whether the interface's draw holds the render side; the model is
    /// then put off to the next frame.
    fn put_off(&self, path: &[u8], material_path: &[u8]) -> bool {
        if self.render.try_borrow_mut().is_ok() {
            return false;
        }
        let mut late = self.late.borrow_mut();
        if !late.waiting.iter().any(|(p, _)| p == path) {
            late.asked += 1;
            late.waiting.push((path.to_vec(), material_path.to_vec()));
            diag::dump(
                DumpFlags::WARNING,
                &format!(
                    "Interface model asked for inside the draw, loaded for the next frame: {}",
                    String::from_utf8_lossy(path)
                ),
            );
        }
        true
    }

    fn open(&self, path: &[u8]) -> Option<UtfFileSystem> {
        UtfFileSystem::open(&self.data, &FsDesc::read(path).with_implementation(b"UTF")).ok()
    }

    /// `ResolveMaterialEntry(path, true, -1)`: the file's libraries, held
    /// by the entry until its last holder lets go.
    fn resolve(&self, path: &[u8]) -> Option<MaterialEntry> {
        if path.is_empty() {
            return None;
        }
        resolve_entry(
            &self.material_cache,
            &self.render,
            &self.registry,
            path,
            true,
            || self.open(path),
        )
    }

    /// `ReleaseMaterialEntrySlot` on each of `entries`.
    fn release(&self, entries: Vec<MaterialEntry>) {
        for entry in entries {
            release_entry(&self.material_cache, &self.render, &self.registry, entry);
        }
    }
}

/// `Dt_name`, the diffuse texture's name.
const DT_NAME: &[u8] = b"Dt_name";
/// The string property type.
const STRING_TYPE: u32 = 7;

/// `FindMaterial(name)` of `SwappedMaterial.cpp`: the first material of
/// group 0 (the library's map) whose name starts with `prefix`, compared
/// without case.
fn find_material_by_prefix<S: ?Sized>(
    library: &crate::render::material::MaterialLibrary<S>,
    prefix: &[u8],
) -> Option<MaterialId> {
    library
        .map()
        .values()
        .filter_map(|e| e.material)
        .find(|&id| {
            library
                .materials()
                .get(id)
                .and_then(|m| m.name().ok())
                .is_some_and(|name| {
                    name.len() >= prefix.len() && name[..prefix.len()].eq_ignore_ascii_case(prefix)
                })
        })
}

/// The indices of a material's string `Dt_name` parameters, with their
/// values.
fn dt_name_parameters<S: ?Sized>(
    material: &dyn crate::render::material::Material<S>,
) -> Vec<(u32, neuron_core::material_data::PropertyValue)> {
    let count = material.parameter_count().unwrap_or(0);
    (0..count)
        .filter(|&i| {
            material
                .parameter_tag(i)
                .ok()
                .flatten()
                .is_some_and(|tag| tag == DT_NAME)
        })
        .filter_map(|i| material.parameter(i).ok().map(|v| (i, v)))
        .filter(|(_, v)| v.kind == STRING_TYPE)
        .collect()
}

impl<B: Backend + 'static> MeshLoader for EngineMeshLoader<B> {
    /// `Win3DModelCachePreload`: an archetype of the name already made is
    /// kept once in the cache (a second reference released); otherwise
    /// the file's libraries (and the auxiliary path's) load, the scene
    /// engine makes the archetype and the cache keeps its handle. False
    /// when the file does not open or gives no archetype.
    fn preload(&mut self, path: &[u8], aux_path: &[u8]) -> bool {
        if path.is_empty() {
            return false;
        }
        let name = path.to_vec();
        let found = self.scene.borrow_mut().find_archetype(name_crc32(&name));
        if let Some(found) = found {
            if self.cache.contains(&found) {
                self.scene.borrow_mut().release_handle(found);
            } else {
                self.cache.push(found);
            }
            return true;
        }
        if self.put_off(path, aux_path) {
            return false;
        }
        let Some(mut fs) = self.open(path) else {
            return false;
        };
        // The model cache keeps both entries with the archetype, so they
        // are never released before the teardown (`Win3DModelCacheClear`).
        let _ = self.resolve(path);
        let _ = self.resolve(aux_path);
        let made = self
            .scene
            .borrow_mut()
            .create_archetype_handle(&name, Some(&mut fs))
            .ok()
            .flatten();
        self.links.borrow_mut().take_made();
        let Some(made) = made else {
            return false;
        };
        if !self.cache.contains(&made) {
            self.cache.push(made);
        }
        true
    }

    fn load_late(&mut self) {
        let waiting = std::mem::take(&mut self.late.borrow_mut().waiting);
        for (path, material_path) in waiting {
            let _ = self.preload(&path, &material_path);
        }
    }

    fn load_material_group(&mut self, path: &[u8]) -> i32 {
        let Some(mut fs) = self.open(path) else {
            return -1;
        };
        let mut side = self.render.borrow_mut();
        side.stack
            .with_batcher(|b, s| {
                let library = b.library_mut();
                let load = library.load_library(s, &mut fs, true);
                let group = load.group.map_or(-1, |g| g as i32);
                library.apply_verify_group(s, group);
                library.resolve_textures_group(s, group, 0.0);
                group
            })
            .unwrap_or(-1)
    }

    fn delete_material_group(&mut self, group: i32) {
        let mut side = self.render.borrow_mut();
        let _ = side
            .stack
            .with_batcher(|b, s| b.library_mut().delete_group(s, group));
    }

    fn material_texture_name(&mut self, prefix: &[u8]) -> Option<DtName> {
        let mut side = self.render.borrow_mut();
        side.stack
            .with_batcher(|b, _| {
                let library = b.library();
                let id = find_material_by_prefix(library, prefix)?;
                let material = library.materials().get(id)?;
                Some(
                    dt_name_parameters(material)
                        .into_iter()
                        .last()
                        .map_or(DtName::Missing, |(_, v)| DtName::Text(v.text)),
                )
            })
            .flatten()
    }

    fn set_material_texture_name(&mut self, prefix: &[u8], name: Option<&[u8]>) -> Option<bool> {
        let mut side = self.render.borrow_mut();
        side.stack
            .with_batcher(|b, s| {
                let library = b.library_mut();
                let id = find_material_by_prefix(library, prefix)?;
                let mut material = library.materials_mut().take(id)?;
                let params = dt_name_parameters(&*material);
                for (index, mut value) in params.iter().cloned() {
                    value.text = name.map(<[u8]>::to_vec);
                    material.set_parameter(s, index, &value);
                }
                material.apply_verify(s);
                // A material whose last reference went while it was out is
                // dropped here.
                drop(library.materials_mut().restore(id, material));
                Some(!params.is_empty())
            })
            .flatten()
    }

    fn find_texture_record(&mut self, name: &[u8]) -> Option<usize> {
        let mut side = self.render.borrow_mut();
        let (textures, _) = side.stack.shading.texture_parts();
        textures.find_texture(name, true).ok().flatten()
    }

    fn release_texture_record(&mut self, record: usize) {
        let mut side = self.render.borrow_mut();
        let (textures, mut pipeline) = side.stack.shading.texture_parts();
        textures.release_record(Some(record), &mut pipeline);
    }

    fn load_swap_texture(&mut self, name: &[u8], utf_file: &[u8]) -> Option<usize> {
        let mut fs = self.open(utf_file);
        let mut side = self.render.borrow_mut();
        let (textures, mut pipeline) = side.stack.shading.texture_parts();
        let loaded = fs.as_mut().is_some_and(|fs| {
            matches!(
                textures.load_library(fs, name, &mut pipeline),
                neuron_core::image::LoadOutcome::Done { result: 0, .. }
            )
        });
        if loaded {
            return textures.find_texture(name, true).ok().flatten();
        }
        let group = fs
            .as_mut()
            .and_then(|fs| textures.load_group(fs, &mut pipeline, true).group)
            .unwrap_or(-1);
        let record = textures.find_texture(name, true).ok().flatten();
        textures.garbage_collect(group, &mut pipeline);
        record
    }

    /// `ClientMeshLoadFromPath`: an archetype of the same name is bound
    /// again; otherwise the file's libraries (and the material path's)
    /// load and the scene engine makes the archetype. `None` when the file
    /// gives no instance.
    fn scene_handle(&self) -> Option<super::SceneHandle> {
        Some(super::SceneHandle::new(
            Rc::clone(&self.scene),
            Rc::clone(&self.animation),
        ))
    }

    fn load_with_libraries(
        &mut self,
        path: &[u8],
        libraries: &[Vec<u8>],
    ) -> Option<Box<dyn ControlMesh>> {
        if self.put_off(path, libraries.first().map_or(b"", Vec::as_slice)) {
            return None;
        }
        let held: Vec<MaterialEntry> = libraries.iter().filter_map(|l| self.resolve(l)).collect();
        let mesh = self.load(path, b"");
        self.release(held);
        mesh
    }

    fn load(&mut self, path: &[u8], material_path: &[u8]) -> Option<Box<dyn ControlMesh>> {
        if path.is_empty() {
            return None;
        }
        // A mesh dropped in a draw that is over goes first, or its archetype
        // would be found.
        if self.render.try_borrow_mut().is_ok() {
            release_retired(&self.material_cache);
        }
        // The archetype is named by the whole relative path, as
        // `FindArchetype({RelPath, GetCRC32(RelPath)})` keys it: the shipped
        // interface has files of one name in several folders.
        let name = path.to_vec();
        let found = self.scene.borrow_mut().find_archetype(name_crc32(&name));
        // The entries of a file loaded here are the holder's
        // (`ClientMeshHolderSetMaterials`); an archetype found again binds
        // without any.
        let mut held = Vec::new();
        let archetype = match found {
            Some(a) => a,
            None => {
                if self.put_off(path, material_path) {
                    return None;
                }
                let mut fs = self.open(path)?;
                held.extend(self.resolve(path));
                held.extend(self.resolve(material_path));
                let made = self
                    .scene
                    .borrow_mut()
                    .create_archetype_handle(&name, Some(&mut fs))
                    .ok()
                    .flatten();
                let Some(made) = made else {
                    self.release(held);
                    return None;
                };
                self.links.borrow_mut().take_made();
                made
            }
        };
        let root = self.scene.borrow_mut().create_instance(archetype);
        self.links.borrow_mut().take_made();
        apply_extents(&self.scene, &self.links);
        let Some(root) = root else {
            self.scene.borrow_mut().release_handle(archetype);
            self.release(held);
            return None;
        };
        self.made.set(self.made.get() + 1);
        // `CompoundInstanceAnalyze(instance, MeshAnalyzeSetUserData,
        // holder floats)`: every instance of the tree reads the holder's
        // floats.
        let floats: UserFloats = Rc::new(Cell::new([1.0; 5]));
        let instances = tree_instances(&self.scene.borrow(), root);
        let table = self.user_floats.clone();
        {
            let mut t = table.borrow_mut();
            for &i in &instances {
                t.insert(i.index() as usize, Rc::clone(&floats));
            }
        }
        // `ClientMeshQueryAabb`: `GetInstanceArchetype`, then the
        // renderer's `GetBounds(archetype, 1.0)`.
        let render = Rc::clone(&self.render);
        let links = Rc::clone(&self.links);
        let bounds: Box<dyn Fn(InstanceId) -> Option<[f32; 6]>> = Box::new(move |root| {
            let archetype = links.try_borrow().ok()?.instance_archetype(root.index());
            if archetype < 0 {
                return None;
            }
            render
                .try_borrow_mut()
                .ok()?
                .manager
                .bounds(archetype, 1.0)
                .1
        });
        let free = {
            let (scene, table) = (Rc::clone(&self.scene), table.clone());
            let cache = Rc::clone(&self.material_cache);
            let render = Rc::clone(&self.render);
            let registry = Rc::clone(&self.registry);
            move || {
                if let Ok(mut t) = table.try_borrow_mut() {
                    for i in &instances {
                        t.remove(&(i.index() as usize));
                    }
                }
                if let Ok(mut scene) = scene.try_borrow_mut() {
                    scene.destroy_instance(root);
                    scene.release_handle(archetype);
                }
                for entry in held {
                    release_entry(&cache, &render, &registry, entry);
                }
            }
        };
        let (cache, render) = (Rc::clone(&self.material_cache), Rc::clone(&self.render));
        Some(Box::new(EngineMesh {
            retire: Some(Box::new(move || retire(&cache, &render, Box::new(free)))),
            scene: Rc::clone(&self.scene),
            bounds,
            root,
            floats,
            table,
        }))
    }
}

/// The instance and every instance below it, parents first
/// (`CompoundInstanceAnalyze`'s order).
fn tree_instances(scene: &neuron_core::scene::Engine, root: InstanceId) -> Vec<InstanceId> {
    let mut out = vec![root];
    let mut child = None;
    while let Some(c) = scene.related_instance(Some(root), 1, child) {
        out.extend(tree_instances(scene, c));
        child = Some(c);
    }
    out
}

/// A control's instance tree in the engine's scene (the mesh holder); the
/// instance is destroyed, the archetype released and then its files'
/// material entries (`ClientMeshHolderRelease`) when it drops. Its
/// floats are every instance's user data (the render stack's
/// [`UserFloatTable`]).
pub struct EngineMesh {
    /// Frees all of it: at the drop, or after the draw it happens in.
    retire: Option<Box<dyn FnOnce()>>,
    scene: SharedScene,
    /// The renderer's box of the root's archetype.
    bounds: Box<dyn Fn(InstanceId) -> Option<[f32; 6]>>,
    root: InstanceId,
    floats: UserFloats,
    table: UserFloatTable,
}

impl EngineMesh {
    fn update(&self) {
        if let Ok(mut scene) = self.scene.try_borrow_mut() {
            scene.update_instance(Some(self.root), 0);
        }
    }
}

impl ControlMesh for EngineMesh {
    fn transform(&self) -> Transform {
        self.scene.try_borrow().map_or(Transform::IDENTITY, |s| {
            s.instance_transform(Some(self.root))
        })
    }

    fn set_position(&mut self, position: Vector) {
        self.put_position(position);
        self.update();
    }

    fn set_orientation(&mut self, orientation: Matrix) {
        self.put_orientation(orientation);
        self.update();
    }

    fn set_transform(&mut self, transform: Transform) {
        if let Ok(mut scene) = self.scene.try_borrow_mut() {
            scene.set_instance_matrix(Some(self.root), &transform);
        }
        self.update();
    }

    fn hardpoint(&self, name: &[u8]) -> Option<Transform> {
        let scene = self.scene.try_borrow().ok()?;
        // `GetInstanceArchetype` of the holder's instance: of a compound
        // file its root part's, which has the file's hardpoints (PT140).
        let data = scene
            .component::<Hardpoints>()?
            .get(scene.instance_archetype(self.root)?, name_crc32(name))?;
        Some(Transform::new(data.orientation(), data.position()))
    }

    fn radius(&self, flags: u32) -> f32 {
        self.scene
            .try_borrow_mut()
            .map_or(0.0, |mut s| s.instance_extent(Some(self.root), flags).0)
    }

    fn extent(&self, flags: u32) -> (f32, Vector) {
        self.scene
            .try_borrow_mut()
            .map_or((0.0, Vector::ZERO), |mut s| {
                s.instance_extent(Some(self.root), flags)
            })
    }

    fn part_spheres(&self) -> Vec<(f32, Vector)> {
        let Ok(mut scene) = self.scene.try_borrow_mut() else {
            return Vec::new();
        };
        let parts = tree_instances(&scene, self.root);
        parts
            .into_iter()
            .skip(1)
            .map(|part| {
                let (radius, centre) = scene.instance_extent(Some(part), 0);
                let xform = scene.instance_transform(Some(part));
                (radius, neuron_core::math::transform_xform(&xform, centre))
            })
            .collect()
    }

    fn aabb(&self) -> Option<[f32; 6]> {
        (self.bounds)(self.root)
    }

    fn put_orientation(&mut self, orientation: Matrix) {
        if let Ok(mut scene) = self.scene.try_borrow_mut() {
            scene.set_instance_orientation(Some(self.root), &orientation);
        }
    }

    fn put_position(&mut self, position: Vector) {
        if let Ok(mut scene) = self.scene.try_borrow_mut() {
            scene.set_instance_position(Some(self.root), position);
        }
    }

    fn engine_instance(&self) -> Option<u32> {
        Some(self.root.index())
    }

    fn user_floats(&self) -> Option<UserFloats> {
        Some(Rc::clone(&self.floats))
    }

    fn set_root_user_floats(&mut self, floats: UserFloats) {
        self.table
            .borrow_mut()
            .insert(self.root.index() as usize, floats);
    }
}

impl Drop for EngineMesh {
    fn drop(&mut self) {
        if let Some(retire) = self.retire.take() {
            retire();
        }
    }
}
