//! The loading screen's frame (`LoadingScreen::Update`,
//! `loading_screen.cpp`): a whole frame begun, drawn and presented from
//! inside a load, outside the engine's own [`Engine::frame`]. The game's
//! loading screen decides when one is drawn (its `Refresh`) and what it
//! shows; the engine draws it ([`Engine::present_loading_frame`]).
//!
//! The frame is `BeginClientRenderFrame` (the two states of
//! `TryBeginFrame`), then the screen's image object's `Draw` when it has
//! one (the loading picture, or nothing when it did not load), else the
//! black clear when the screen asks for it
//! (`Win3DSetPipelineClearColor(0)`, `ClearWin3DBuffers(0x4100)`), then
//! when the bar shows: `Win3DBeginDraw`, `TickMaterialAnimationPlayback`
//! by the bar's capped time, the bar's mesh and its caption drawn through
//! the interface's draw host (their slot 13), `Win3DEndDraw`; last
//! `UiOverlayPrepPipeline`, `EndClientRenderScene` and
//! `PresentClientRenderFrame`. The scene, the interface's other windows,
//! the cursor and the fade are not drawn: the loading frame has none of
//! them.

use neuron_core::diag::tick_profile::{self, ClientTickSection};

use crate::render::ff::device::{Backend, ClearFlags};
use crate::ui::tree::{DrawHost, NodeId, Ui};
use crate::ui::win3d_immediate::FfPipeline;
use crate::ui::win3d_renderables::{font_atlas_key, prep_ui_overlay};

use super::Engine;
use super::scene_host::RenderSide;
use super::ui_host::UiHost;

/// `D3DRS_DITHERENABLE`.
const RS_DITHERENABLE: u32 = 26;
/// `D3DTSS_MIPFILTER`.
const TSS_MIPFILTER: u32 = 18;
/// `ClearWin3DBuffers(0x4100)`'s clear colour after
/// `Win3DSetPipelineClearColor(0, 0, 0, 0)`.
const CLEAR_ZERO: u32 = 0;

/// What one loading frame shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LoadingFrame<'a> {
    /// The screen's image object is set (`LoadingScreen +0x04`, from
    /// `LoadingScreenSetImage`): its `Draw` in place of the clear, which
    /// draws the engine's loading picture ([`Engine::load_loading_image`])
    /// when it loaded and nothing when it did not.
    pub image: bool,
    /// The black clear (`bClear`), when the screen has no image object.
    pub clear: bool,
    /// The bar's draws, in order (its mesh, then its caption), with the
    /// time the material animations advance by first; `None` when the bar
    /// does not show.
    pub bar: Option<(&'a [NodeId], f32)>,
}

/// What a loading frame drew.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadingFrameReport {
    /// The frame was presented.
    pub presented: bool,
    /// The device's draw calls in it.
    pub draws: usize,
}

/// `BeginClientRenderFrame` (`TryBeginFrame`'s two states), then the clear
/// in `clear`'s colour (`ClearWin3DBuffers(0x4100)`) when one is given.
pub(super) fn begin_loading_frame<B: Backend + 'static>(
    side: &mut RenderSide<B>,
    clear: Option<u32>,
) {
    tick_profile::begin_render();
    let device = &mut side.stack.shading.device;
    let _ = device.state.set_render_state_raw(RS_DITHERENABLE, 0);
    let _ = device.state.set_stage_state_raw(0, TSS_MIPFILTER, 1);
    if let Some(colour) = clear {
        device.state.set_pipeline(
            crate::render::ff::state::PipelineProperty::ClearColor,
            colour,
        );
        device.clear(ClearFlags::TARGET | ClearFlags::DEPTH, None);
    }
}

impl<B: Backend + 'static> Engine<B> {
    /// `LoadingScreen::Update`'s frame (see the module documentation).
    /// The engine's frame count does not move: the reference's loading
    /// frames are not client frames.
    pub fn present_loading_frame(&mut self, frame: LoadingFrame<'_>) -> LoadingFrameReport {
        let mut ui = self.ui.take();
        let report = self.present_loading_frame_in(ui.as_mut(), frame);
        self.ui = ui;
        report
    }

    /// [`Engine::present_loading_frame`] with the interface `ui` the bar's
    /// windows are in, for a caller that holds it out of the engine
    /// ([`Engine::with_ui_taken`]: the intro menu's update, whose loading
    /// screen draws its frames from inside it).
    pub fn present_loading_frame_in(
        &mut self,
        mut ui: Option<&mut Ui>,
        frame: LoadingFrame<'_>,
    ) -> LoadingFrameReport {
        let render = std::rc::Rc::clone(&self.render);
        let mut side = render.borrow_mut();
        let draws_before = side.stack.shading.device.draw_count;
        begin_loading_frame(
            &mut side,
            (!frame.image && frame.clear).then_some(CLEAR_ZERO),
        );
        if frame.image {
            let surface = ui.as_deref().map(|ui| ui.camera.surface);
            self.loading_image_pass(&mut side, surface);
        }
        if let Some((draws, material_dt)) = frame.bar
            && let Some(ui) = ui.as_deref_mut()
        {
            self.draw_loading_bar(&mut side, ui, draws, material_dt);
        }
        self.end_loading_frame(&mut side, ui);
        let draws = side.stack.shading.device.draw_count - draws_before;
        LoadingFrameReport {
            presented: true,
            draws: usize::try_from(draws).unwrap_or(0),
        }
    }

    /// `UiOverlayPrepPipeline`, `EndClientRenderScene` and
    /// `PresentClientRenderFrame`.
    pub(super) fn end_loading_frame(&mut self, side: &mut RenderSide<B>, ui: Option<&mut Ui>) {
        {
            let shading = &mut side.stack.shading;
            let mut pipe = FfPipeline {
                device: &mut shading.device,
                handles: &shading.handles,
            };
            prep_ui_overlay(
                &mut self.win3d,
                &mut pipe,
                &mut self.quads,
                font_atlas_key(),
            );
        }
        side.stack.flush_all(1);
        self.draw_tick_profile(side, ui);
        {
            let shading = &mut side.stack.shading;
            let mut pipe = FfPipeline {
                device: &mut shading.device,
                handles: &shading.handles,
            };
            super::frame::end_scene(&mut self.win3d, &mut pipe);
        }
        tick_profile::end_render();
        let _present = tick_profile::scope(ClientTickSection::Present);
        side.stack.shading.device.present();
        self.win3d
            .on_present_frame(self.options.get(super::options::LIKE_PETAL));
    }

    /// `Win3DBeginDraw`, the material animations' tick, each draw's slot
    /// 13, `Win3DEndDraw`.
    fn draw_loading_bar(
        &mut self,
        side: &mut RenderSide<B>,
        ui: &mut Ui,
        draws: &[NodeId],
        material_dt: f32,
    ) {
        let Some(data) = self.data.as_ref() else {
            return;
        };
        let RenderSide { stack, manager } = &mut *side;
        // `TickMaterialAnimationPlayback(Bar->Fraction)`.
        stack.shading.textures.tick_all(0, material_dt);
        if let Some(animations) = stack.shading.animations.as_mut() {
            animations.tick_instances(-1, material_dt);
        }
        let camera = ui.camera;
        let mut host = UiHost::new(
            stack,
            manager,
            data,
            self.appearance.as_ref(),
            &mut self.win3d,
            &mut self.batchers,
            &mut self.quads,
            &camera,
            super::ui_host::UiPassState {
                options: &self.options,
                lights: &mut self.lights,
                deform: None,
            },
        );
        host.begin_draw(&camera);
        for &id in draws {
            if ui.contains(id) {
                ui.draw_node(id, &mut host);
            }
        }
        host.end_draw();
        drop(host);
        let _ = super::frame::flush_quads(&mut self.quads, &mut side.stack.shading);
    }
}
