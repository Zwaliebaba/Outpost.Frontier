//! The new character's pilot on the creation page (`UIWinDeform`,
//! `ui_win_deform.cpp`): the "BaseCostume" window with a camera of its own
//! and the pilot's body, which moves by the pilot's `body.anim` scripts.
//!
//! The window poses, frames and draws the body. The client makes it, plays
//! its animations and walks it ([`serve`]), as it does the comm's talking
//! heads, whose list and animations' database it shares.

use neuron_client::engine::{DeformableId, DeformablePlay};
use neuron_client::ui::camera::Camera;
use neuron_client::ui::immediate::capability as cap;
use neuron_client::ui::page::EntryPayload;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Ui, Widget};
use neuron_core::math::{Matrix, Transform, Vector, mul_transform};

use crate::engine_instance::InstanceEngine;
use crate::hud::comm::{
    CommCostume, PortraitBodies, advance_portrait_body, animate_body, make_portrait_body,
};

/// The page's window.
pub const NAME: &[u8] = b"BaseCostume";
/// `PageCharacterCreate::Create`'s place of the body.
const POSE_Z: f32 = -6.0;
const POSE_HEIGHT: f32 = -0.9;
/// `Update`'s longest step.
const STEP: f32 = 0.2;

/// What of a pilot (`FNewCharPilot`) the window shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PilotLook {
    /// `body`: the costume.
    pub body: Vec<u8>,
    /// `body.anim`.
    pub anims: Vec<Vec<u8>>,
}

/// `UIWinDeform`.
#[derive(Debug, Default)]
pub struct UiWinDeform {
    /// The payload's size.
    width: f32,
    height: f32,
    /// The window's camera, framed on the page.
    camera: Option<Camera>,
    /// The pilot to show, until the client made its body.
    pub wanted: Option<PilotLook>,
    /// Its body.
    pub body: Option<DeformableId>,
}

impl UiWinDeform {
    /// The window's camera, once the page has placed it.
    #[must_use]
    pub fn camera(&self) -> Option<&Camera> {
        self.camera.as_ref()
    }

    /// `PageCharacterCreate::Create`'s camera: the interface's half angle
    /// scaled by the two viewports' widths (over the widescreen factor),
    /// planes 1 and 100.
    fn frame(&mut self, ui: &Ui, rect: [i32; 4]) {
        let scene = &ui.camera;
        let mut camera = Camera::new(scene.surface);
        camera.set_viewport(rect);
        let width = |v: [i32; 4]| f64::from(v[2] - v[0]);
        let scene_width = width(scene.viewport) / scene.hor_plus_scale();
        let half = width(rect) * f64::from(scene.half_fov_x_deg) / scene_width;
        camera.set_half_fov_x(half as f32);
        camera.set_near_far(1.0, 100.0);
        self.camera = Some(camera);
    }
}

impl Widget for UiWinDeform {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        payload: &mut Payload<'_>,
    ) -> bool {
        let ok = ui.base_create(id, parent);
        if let Payload::Page(EntryPayload::Bounds { right, bottom }) = payload {
            (self.width, self.height) = (*right, *bottom);
        }
        ok
    }
    /// `SetTransform`: the window's middle half its size to the right of
    /// and below the place it is given, and the camera's viewport between
    /// its corners on the screen.
    fn set_transform(&mut self, ui: &mut Ui, id: NodeId, transform: &Transform) {
        let corner = |x: f32, y: f32| {
            Transform::new(
                Matrix::IDENTITY,
                Vector::new(self.width * x, self.height * y, 0.0),
            )
        };
        let middle = mul_transform(transform, &corner(0.5, -0.5));
        let project = |x, y| {
            let at = mul_transform(&middle, &corner(x, y)).translation;
            let (x, y, _) = ui.camera.project(at).unwrap_or_default();
            let whole = |v: f32| neuron_core::num::trunc_to_i32(f64::from(v));
            (whole(x), whole(y))
        };
        let ((left, top), (right, bottom)) = (project(-0.5, 0.5), project(0.5, -0.5));
        self.set_orientation(ui, id, middle.rotation);
        self.set_position(ui, id, middle.translation);
        self.frame(ui, [left, top, right, bottom]);
    }
    /// `Draw`: the body through the window's camera and viewport, culled
    /// and tested `LESSEQUAL`; then the children.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if let (Some(body), Some(camera)) = (self.body, self.camera) {
            let view = self.camera.as_mut().map(Camera::view_transform);
            if let Some(imm) = host.immediate() {
                imm.set_perspective(camera.fov_y_deg, camera.aspect, camera.z_near, camera.z_far);
                imm.bind_modelview_in(&view.unwrap_or(Transform::IDENTITY), &Transform::IDENTITY);
                imm.set_viewport(Some(camera.viewport));
                imm.enable(cap::CULL_FACE);
                imm.enable(cap::DEPTH_TEST);
                imm.set_depth_func(4);
                imm.set_depth_write(true);
            }
            host.draw_deformable(body, &camera);
            if let Some(imm) = host.immediate() {
                imm.set_viewport(Some(ui.camera.viewport));
                imm.apply_interface_camera();
            }
        }
        ui.draw_children(id, host);
    }
}

/// The client's part, each frame: the body `made` before goes when its
/// window does; the open page's window gets the body it asks for
/// (`ShowSelection`: posed, its scripts played, settled for 0.1 s, stopped
/// and played again), and a body there is walks on by `dt` in steps of at
/// most 0.2 s (`Update`).
pub fn serve(
    ui: Option<&mut Ui>,
    engine: &mut dyn InstanceEngine,
    game: Option<&game_sim::data::config::GameData>,
    bodies: &mut PortraitBodies,
    made: &mut Option<DeformableId>,
    dt: f32,
) {
    let window = ui.and_then(|ui| {
        let id = ui.find_by_name(NAME)?;
        ui.widget_mut::<UiWinDeform>(id)
    });
    let Some(window) = window else {
        if let Some(body) = made.take() {
            bodies.delete(body, engine);
        }
        return;
    };
    if let (Some(look), Some(game)) = (window.wanted.take(), game) {
        if let Some(old) = made.take() {
            bodies.delete(old, engine);
        }
        *made = make(engine, game, bodies, &look);
        window.body = *made;
    } else if let Some(body) = window.body {
        let mut left = dt;
        while left > 0.0 {
            let step = left.min(STEP);
            advance_portrait_body(engine, bodies, body, step);
            left -= step;
        }
    }
}

/// `SetCostume` and the page's animations.
fn make(
    engine: &mut dyn InstanceEngine,
    game: &game_sim::data::config::GameData,
    bodies: &mut PortraitBodies,
    look: &PilotLook,
) -> Option<DeformableId> {
    let id = game_sim::data::costume::nickname_id(&look.body);
    game.costumes.find_costume(id)?;
    let mut reports = game_sim::data::Reports(Vec::new());
    let costume = game.costumes.get_costume(id, &mut reports);
    let costume = CommCostume {
        parts: costume.part_ids,
        accessories: costume.accessory_ids,
    };
    let Some(made) = make_portrait_body(engine, game, &costume) else {
        neuron_core::diag::dump(
            neuron_core::diag::DumpFlags::ERROR,
            &format!(
                "Client\\Interface\\UIWin.cpp(528) : NOTICE:General:Failed to create costume \
                 \"{}\".\n",
                String::from_utf8_lossy(&look.body)
            ),
        );
        return None;
    };
    let body = made.body;
    bodies.bodies.push(made);
    // `PoseBody`: half a turn about Y, to face the camera.
    let (sin, cos) = f64::from(std::f32::consts::PI).sin_cos();
    let (sin, cos) = (sin as f32, cos as f32);
    let turned = [cos, 0.0, sin, 0.0, 1.0, 0.0, -sin, 0.0, cos];
    let place = [0.0, 0.0, POSE_Z];
    engine.set_character_pose(body, Some(&place), Some(&turned), Some(POSE_HEIGHT));
    bodies.load_animations(engine, game);
    let play = DeformablePlay::character(true);
    animate_body(engine, bodies, body, &look.anims, &play, &play);
    Some(body)
}
