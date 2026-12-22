//! The cockpit mesh of the first-person view (`FFirstPersonCamera`'s mesh
//! holder and the cockpit pass of `FirstPersonCameraSceneDraw`,
//! `space_camera_first.cpp`; D2046).
//!
//! `FirstPersonCameraLoad` loads the cockpit file's `mesh` with its
//! `material_library` at the space entry ([`CockpitMesh::load`]), and the
//! space teardown releases it. The camera's update poses it
//! ([`crate::space_camera_first`]). With an object watched, the camera's
//! draw then runs the scene, clears the depth buffer, draws the suns'
//! effects, with the `cockpit` option above 0.999 the mesh lit at its own
//! place ([`CockpitMesh::draw`], drawn by
//! [`neuron_client::engine::SceneDraw::cockpit_pass`]), and the suns'
//! flares over it.

use neuron_client::engine::light::ambient_bytes;
use neuron_client::engine::{CockpitDraw, CockpitLighting, ModelId};
use neuron_core::math::{Transform, Vector, transform_xform};

use crate::scene_lights::{ObjectNebula, SceneLights};
use crate::space_camera_first::COCKPIT_OPTION_THRESHOLD;
use crate::space_scene::{SceneFrame, SceneModels, object_nebula};

/// What the first-person view adds to a frame's scene.
#[derive(Clone, Debug, PartialEq)]
pub struct FirstPersonDraw {
    /// The cockpit pass; `None` with the `cockpit` option at or under
    /// 0.999.
    pub cockpit: Option<CockpitDraw>,
}

/// What [`CockpitMesh::draw`] reads of the space state.
#[derive(Clone, Copy, Debug)]
pub struct CockpitInputs {
    /// The mesh's pose, from the camera's update.
    pub pose: Transform,
    /// `FindPerfOption("cockpit")->Applied`.
    pub option: f32,
    /// `SpaceEffectPerfOneMinus()`: 1 less `G_GenericEffectPerf`.
    pub effect_perf_one_minus: f64,
    /// The player's ship's position (`Slot18c` answers the nebula there).
    pub ship: Option<Vector>,
    /// The jump effect's ambient while the player's jump is in the tunnel
    /// (jump states 2 and 3): `Some(None)` for an effect without one.
    pub tunnel: Option<Option<[u8; 3]>>,
    /// The system's `[Ambient]`.
    pub base_ambient: [u8; 3],
}

/// The cockpit's mesh holder.
#[derive(Debug, Default)]
pub struct CockpitMesh {
    model: Option<usize>,
}

impl CockpitMesh {
    /// `ClientMeshHolderLoad(mesh, material_library)`: nothing loaded for
    /// an empty name. The model is hidden from the scene's own passes.
    pub fn load(&mut self, models: &mut dyn SceneModels, mesh: Option<&[u8]>, library: &[u8]) {
        self.release(models);
        let Some(mesh) = mesh else {
            return;
        };
        let materials: Vec<Vec<u8>> = (!library.is_empty())
            .then(|| library.to_vec())
            .into_iter()
            .collect();
        self.model = models.create_model_with_materials(mesh, &materials);
        if let Some(model) = self.model {
            models.set_model_visible(model, false);
        }
    }

    /// `FirstPersonCameraReleaseMesh`.
    pub fn release(&mut self, models: &mut dyn SceneModels) {
        if let Some(model) = self.model.take() {
            models.destroy_model(model);
        }
    }

    /// The mesh's model (`ClientMeshHolderHasInstance`).
    #[must_use]
    pub fn model(&self) -> Option<usize> {
        self.model
    }

    /// The frame's cockpit pass: the mesh at its pose, lit in the jump
    /// tunnel by the jump effect's ambient alone, and otherwise as an
    /// object at the mesh's own bounding sphere with the ship's nebula,
    /// caller-flagged lights included unless the generic effects' option
    /// lowers them.
    pub fn draw(
        &self,
        models: &mut dyn SceneModels,
        lights: &mut SceneLights,
        frame: &SceneFrame<'_>,
        inputs: &CockpitInputs,
    ) -> FirstPersonDraw {
        if let Some(model) = self.model {
            models.place_model(model, &inputs.pose);
        }
        if f64::from(inputs.option) <= COCKPIT_OPTION_THRESHOLD || inputs.option.is_nan() {
            return FirstPersonDraw { cockpit: None };
        }
        let lighting = match inputs.tunnel {
            Some(ambient) => CockpitLighting::Tunnel(ambient.map(ambient_bytes)),
            None => {
                let (radius, centre) = self
                    .model
                    .map_or((0.0, Vector::ZERO), |m| models.model_extent(m));
                let centre = transform_xform(&inputs.pose, centre).to_words();
                let nebula: Option<ObjectNebula> = inputs
                    .ship
                    .and_then(|p| object_nebula(frame, p.to_words(), centre));
                CockpitLighting::Object(lights.object_lighting_in(
                    centre,
                    radius,
                    inputs.effect_perf_one_minus >= 0.999,
                    inputs.base_ambient,
                    frame.lighting,
                    frame.now,
                    nebula.as_ref(),
                ))
            }
        };
        FirstPersonDraw {
            cockpit: Some(CockpitDraw {
                model: self.model.map(ModelId::from_index),
                lighting,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::{ClientObject, ClientObjects, ObjectPose, ObjectView};
    use crate::scene_lights::LightingOptions;
    use crate::space_scene::SceneOptions;
    use neuron_client::engine::light::ModelLighting;
    use neuron_core::math::Matrix;

    /// One model, with what was asked of it.
    #[derive(Default)]
    struct Models {
        made: Vec<(Vec<u8>, Vec<Vec<u8>>)>,
        placed: Option<Transform>,
        visible: Option<bool>,
        destroyed: usize,
    }

    impl SceneModels for Models {
        fn create_model(&mut self, path: &[u8]) -> Option<usize> {
            self.create_model_with_materials(path, &[])
        }
        fn create_model_with_materials(
            &mut self,
            path: &[u8],
            materials: &[Vec<u8>],
        ) -> Option<usize> {
            self.made.push((path.to_vec(), materials.to_vec()));
            Some(7)
        }
        fn model_extent(&mut self, _: usize) -> (f32, Vector) {
            (2.0, Vector::new(1.0, 0.0, 0.0))
        }
        fn place_model(&mut self, _: usize, transform: &Transform) {
            self.placed = Some(*transform);
        }
        fn set_model_visible(&mut self, _: usize, visible: bool) {
            self.visible = Some(visible);
        }
        fn destroy_model(&mut self, _: usize) {
            self.destroyed += 1;
        }
        fn set_starspheres(&mut self, _: &[usize]) {}
        fn set_model_lighting(&mut self, _: usize, _: Option<ModelLighting>) {}
    }

    struct NoView;
    impl ObjectView for NoView {
        fn pose(&self, _: &ClientObject) -> Option<ObjectPose> {
            None
        }
        fn model_file(&self, _: &ClientObject) -> Option<Vec<u8>> {
            None
        }
    }

    fn inputs() -> CockpitInputs {
        CockpitInputs {
            pose: Transform::new(Matrix::IDENTITY, Vector::new(100.0, 0.0, 0.0)),
            option: 1.0,
            effect_perf_one_minus: 0.0,
            ship: None,
            tunnel: None,
            base_ambient: [10, 20, 30],
        }
    }

    fn draw(mesh: &CockpitMesh, models: &mut Models, inputs: &CockpitInputs) -> FirstPersonDraw {
        let objects = ClientObjects::default();
        let frame = SceneFrame {
            options: SceneOptions {
                background: true,
                stars: true,
                objects: true,
                ships: true,
                projectiles: true,
                debris: true,
                solar: true,
                planets: true,
                sun: true,
            },
            objects: &objects,
            view: &NoView,
            player: None,
            first_person: true,
            camera: None,
            lighting: LightingOptions {
                lighting: true,
                ambient: 5,
            },
            now: 0.0,
            draw_range: 20_000.0,
            fields: None,
            pieces: &[],
            pilots: None,
            jump_tunnel: false,
            tunnel_lighting: Default::default(),
            frustum: None,
        };
        mesh.draw(models, &mut SceneLights::default(), &frame, inputs)
    }

    /// `FirstPersonCameraLoad`: the mesh with its material library, hidden
    /// from the scene's passes; none for an empty name; released once.
    #[test]
    fn the_mesh_loads_hidden_with_its_library() {
        let mut models = Models::default();
        let mut mesh = CockpitMesh::default();
        mesh.load(&mut models, None, b"a.mat");
        assert!(models.made.is_empty() && mesh.model().is_none());
        mesh.load(&mut models, Some(b"c.cmp"), b"a.mat");
        assert_eq!(models.made[0], (b"c.cmp".to_vec(), vec![b"a.mat".to_vec()]));
        assert_eq!(models.visible, Some(false));
        // Loaded again: the instance before goes first. No library, no file.
        mesh.load(&mut models, Some(b"d.cmp"), b"");
        assert_eq!(models.destroyed, 1);
        assert_eq!(models.made[1], (b"d.cmp".to_vec(), Vec::new()));
        mesh.release(&mut models);
        mesh.release(&mut models);
        assert_eq!(models.destroyed, 2);
    }

    /// The pass needs the applied option strictly above 0.999.
    #[test]
    fn the_cockpit_option_gates_the_pass() {
        let mut models = Models::default();
        let mut mesh = CockpitMesh::default();
        mesh.load(&mut models, Some(b"c.cmp"), b"");
        for (option, drawn) in [
            (-1.0, false),
            (0.0, false),
            (0.998, false),
            (f32::NAN, false),
            (1.0, true),
        ] {
            let pass = draw(&mesh, &mut models, &CockpitInputs { option, ..inputs() });
            assert_eq!(pass.cockpit.is_some(), drawn, "{option}");
        }
        assert_eq!(models.placed, Some(inputs().pose), "posed");
        // Without a mesh the pass still runs its camera, lights and range.
        let pass = draw(&CockpitMesh::default(), &mut models, &inputs());
        assert_eq!(pass.cockpit.expect("the pass").model, None);
    }

    /// Lit as an object in space; in the tunnel by the jump's ambient
    /// alone, or with the state as it is when the effect has none.
    #[test]
    fn the_tunnel_lights_the_cockpit_with_the_jumps_ambient() {
        let mut models = Models::default();
        let mut mesh = CockpitMesh::default();
        mesh.load(&mut models, Some(b"c.cmp"), b"");
        let mut lit = |tunnel| {
            draw(&mesh, &mut models, &CockpitInputs { tunnel, ..inputs() })
                .cockpit
                .expect("the pass")
        };
        let space = lit(None);
        assert_eq!(space.model, Some(ModelId::from_index(7)));
        assert_eq!(
            space.lighting,
            CockpitLighting::Object(ModelLighting {
                ambient: ambient_bytes([15, 25, 35]),
                lights: Vec::new(),
                fog: None,
                unlit: false,
            })
        );
        assert_eq!(
            lit(Some(Some([1, 2, 3]))).lighting,
            CockpitLighting::Tunnel(Some(ambient_bytes([1, 2, 3])))
        );
        assert_eq!(lit(Some(None)).lighting, CockpitLighting::Tunnel(None));
    }
}
