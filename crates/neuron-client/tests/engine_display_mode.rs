//! D1106: a new display mode (`RenderMgrCreateBuffers` after
//! `SetRenderModeWithFallback`) resizes the back buffer, applies the gamma
//! again for the mode's full screen, sets the full viewport, scales the
//! rich text for the new height and gives the interface's scene camera the
//! new surface, its aspect and widescreen mapping re-derived.

use std::fs;
use std::path::PathBuf;

use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::render::ff::gamma::GammaRamp;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::window::DisplayMode;

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("outpost-mode-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_new_mode_resizes_the_buffers_and_rederives_the_interface() {
    let data = scratch();
    let windowed = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, windowed);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine = Engine::new(config, RecordingBackend::default()).expect("the engine");
    engine.apply_gamma(1.6);
    // Windowed, the screen shows the identity ramp.
    assert_eq!(engine.device().backend.gamma, Some(GammaRamp::default()));
    {
        let ui = engine.ui_mut().unwrap();
        assert_eq!(
            (ui.camera.surface.width, ui.camera.surface.height),
            (640, 480)
        );
    }

    let wide = DisplayMode {
        width: 1280,
        height: 720,
        fullscreen: true,
    };
    engine.set_display_mode(wide);
    assert_eq!(engine.mode(), wide);
    {
        let device = engine.device();
        // The back buffer and the scaled targets at the new size.
        assert_eq!(device.backend.ex.resizes, [(1280, 720)]);
        assert_eq!(device.ex.back_buffer(), (1280, 720));
        let viewport = device.viewport();
        assert_eq!((viewport.width, viewport.height), (1280, 720));
        // Full screen: the ramp of the gamma kept from before shows.
        let ramp = device.backend.gamma.clone().expect("a ramp");
        assert_ne!(ramp, GammaRamp::default());
    }
    let ui = engine.ui_mut().unwrap();
    let camera = &ui.camera;
    assert_eq!((camera.surface.width, camera.surface.height), (1280, 720));
    assert_eq!(camera.viewport, [0, 0, 1279, 719]);
    // The aspect follows the surface (16:9 now, 4:3 before).
    assert!((f64::from(camera.aspect) - 1280.0 / 720.0).abs() < 1e-6);
    // The rich text scales for the new height (`InitializeRichText`).
    let fonts = ui.fonts.as_ref().unwrap();
    assert_eq!(
        (fonts.env.surface_width, fonts.env.surface_height),
        (1280, 720)
    );
    assert_eq!(fonts.rich.scale_x, (720.0_f64 / 768.0) as f32);

    // Back to a window: the identity ramp shows again.
    engine.set_display_mode(windowed);
    assert_eq!(engine.device().backend.gamma, Some(GammaRamp::default()));
    let _ = fs::remove_dir_all(&data);
}
