//! The mesh spheres the render component gives each new instance
//! (`RendComp`'s render manager with its `[RenderManager]` plugins): each
//! level of the archetype (`MultiLevel`, or the single one) offered to the
//! plugins, and at `CreateInstance` each level's mesh instance made in
//! order. A `Sphere` level sets the instance's own extent to its radius
//! (times its scale, 1 without the client's materials) about its origin
//! (`FSphereMeshPlugin::CreateMeshInstance`). A `VMeshPart` level, which
//! only the client's plugins claim, sets the `VMeshRef`'s bounding sphere
//! (its centre and radius) when the instance's own extent is not yet
//! positive (`FVMeshPlugin::CreateMeshInstance`).
//!
//! The dedicated server's plugins (`NeuronComponentssrv.ini`: `SphereMesh`
//! then `TriMesh`, no `VMesh`) are the default ([`MeshSpheres::server`]).
//! A single-player world shares the client process's engine, set up from
//! `NeuronComponents.ini` (`VMesh`, `TriMesh`, `SphereMesh`), and takes
//! [`MeshSpheres::client`]. A simulation without a renderer adds this
//! component and applies the spheres after each instance it makes
//! ([`apply_pending`]); the client's renderer sets its own.
//!
//! The trimesh plugin's sphere (`FTriMeshPlugin::CreateMeshInstance`) is
//! not here: no ship, solar or equipment model of the data is a trimesh.
//! Nor is the scale an `AtmosphereMaterial` gives a sphere, which needs
//! the client's materials (D1420).

use std::any::Any;
use std::collections::BTreeMap;

use super::SceneError;
use super::engine::{ArchetypeId, Engine, EngineComponent, InstanceId};
use crate::math::Vector;
use crate::mesh_data::render::{self, RenderClaim, RenderPlugin};
use crate::vfs::FileSystem;

/// The dedicated server's `[RenderManager]` plugins, in order.
const SERVER_PLUGINS: [RenderPlugin; 2] = [
    RenderPlugin::SphereMesh,
    RenderPlugin::TriMesh { tristrips: false },
];

/// What a level's mesh gives its instances.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MeshSphere {
    /// A `Sphere`'s extent (its radius, times the scale when it is not
    /// negative) about the origin, set whatever the instance had.
    Sphere { extent: f32 },
    /// A `VMeshRef`'s bounding sphere, set only over an extent that is not
    /// positive.
    VMesh { extent: f32, centre: Vector },
}

/// The component.
#[derive(Debug)]
pub struct MeshSpheres {
    plugins: &'static [RenderPlugin],
    archetypes: BTreeMap<ArchetypeId, Vec<MeshSphere>>,
    pending: Vec<(InstanceId, MeshSphere)>,
}

impl Default for MeshSpheres {
    fn default() -> Self {
        Self::server()
    }
}

impl MeshSpheres {
    /// The dedicated server's render component (`NeuronComponentssrv.ini`).
    #[must_use]
    pub fn server() -> Self {
        Self::with_plugins(&SERVER_PLUGINS)
    }

    /// The client's render component (`NeuronComponents.ini`), which a
    /// single-player server shares.
    #[must_use]
    pub fn client() -> Self {
        Self::with_plugins(&render::CLIENT_PLUGINS)
    }

    fn with_plugins(plugins: &'static [RenderPlugin]) -> Self {
        Self {
            plugins,
            archetypes: BTreeMap::new(),
            pending: Vec::new(),
        }
    }

    /// The instances made since the last call, with their spheres.
    fn take_pending(&mut self) -> Vec<(InstanceId, MeshSphere)> {
        std::mem::take(&mut self.pending)
    }
}

/// The spheres of the instances the engine made since the last call, set
/// as the render component sets them (`SetInstanceExtent(instance, 1, ..)`).
pub fn apply_pending(engine: &mut Engine) {
    let Some(pending) = engine
        .component_mut::<MeshSpheres>()
        .map(MeshSpheres::take_pending)
    else {
        return;
    };
    for (instance, sphere) in pending {
        match sphere {
            MeshSphere::Sphere { extent } => {
                engine.set_instance_extent(Some(instance), 1, extent, Vector::ZERO);
            }
            MeshSphere::VMesh { extent, centre } => {
                // `GetInstanceExtent(instance, 1)`, then `Radius <= 0.0f`
                // (an unordered radius keeps its extent).
                let own = engine.instance_own_extent(Some(instance));
                if own.is_some_and(|(radius, _)| radius <= 0.0) {
                    engine.set_instance_extent(Some(instance), 1, extent, centre);
                }
            }
        }
    }
}

impl EngineComponent for MeshSpheres {
    fn create_archetype(
        &mut self,
        archetype: ArchetypeId,
        fs: &mut dyn FileSystem,
    ) -> Result<(), SceneError> {
        let Some(archetype_levels) =
            render::create_archetype(fs, self.plugins).map_err(|e| SceneError::Malformed(e.0))?
        else {
            return Ok(());
        };
        let spheres: Vec<MeshSphere> = archetype_levels
            .levels
            .iter()
            .filter_map(|level| match &level.claim {
                RenderClaim::Sphere(s) => {
                    let extent = if 0.0 <= s.radius {
                        #[allow(clippy::cast_possible_truncation)]
                        let scaled = (f64::from(s.scale) * f64::from(s.radius)) as f32;
                        scaled
                    } else {
                        s.radius
                    };
                    Some(MeshSphere::Sphere { extent })
                }
                RenderClaim::VMesh(part) => {
                    let r = &part.mesh_ref;
                    Some(MeshSphere::VMesh {
                        extent: r.radius,
                        centre: Vector::new(r.center[0], r.center[1], r.center[2]),
                    })
                }
                RenderClaim::TriMesh(_) => None,
            })
            .collect();
        if !spheres.is_empty() {
            self.archetypes.insert(archetype, spheres);
        }
        Ok(())
    }

    fn duplicate_archetype(&mut self, new: ArchetypeId, old: ArchetypeId) {
        if let Some(s) = self.archetypes.get(&old).cloned() {
            self.archetypes.entry(new).or_insert(s);
        }
    }

    fn destroy_archetype(&mut self, archetype: ArchetypeId) {
        self.archetypes.remove(&archetype);
    }

    fn create_instance(&mut self, instance: InstanceId, archetype: ArchetypeId) {
        if let Some(levels) = self.archetypes.get(&archetype) {
            self.pending.extend(levels.iter().map(|&s| (instance, s)));
        }
    }

    fn destroy_instance(&mut self, instance: InstanceId) {
        self.pending.retain(|(i, _)| *i != instance);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
