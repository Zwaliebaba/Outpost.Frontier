//! The display gamma (`gamma_ramp`, `ApplyGammaRampOption`,
//! `RenderMgrApplyGamma`) over the original data's engine (`outdir/`,
//! decision O15).
//!
//! - `the_gamma_option_reaches_the_renderers_ramp`: a PerfOptions.ini
//!   saved with `gamma_ramp` 1.0 loads back with the option applied. Its
//!   `G_RenderGamma` (the value plus 1, 2.0) handed to a full-screen
//!   engine makes the ramp the backend presents
//!   `SetGammaFunction(7, 2.0, 0, 1, 0)`'s, not the 1.3 seed's. A windowed
//!   engine presents the identity ramp, whatever its ramp.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};

use game_app::perf_options::{PerfDisplay, PerfOptions, gamma_of_option};
use neuron_client::engine::{DEFAULT_GAMMA, Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::render::ff::gamma::{Gamma, GammaRamp};
use neuron_client::window::DisplayMode;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn engine(root: &Path, fullscreen: bool) -> Engine<RecordingBackend> {
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen,
    };
    let mut config = EngineConfig::new(root.join("data"), mode);
    config.engine_ini = std::fs::read(root.join("NeuronComponents.ini")).ok();
    config.client_ini = std::fs::read(root.join("OutpostFrontier.ini")).ok();
    config.audio_device = false;
    Engine::new(config, RecordingBackend::default()).expect("the engine")
}

/// `SetGammaFunction(7, gamma, 0, 1, 0)`'s ramp.
fn curve(gamma: f32) -> GammaRamp {
    let mut g = Gamma::default();
    g.set_function(7, gamma, 0.0, 1.0, 0.0);
    g.ramp
}

#[test]
fn the_gamma_option_reaches_the_renderers_ramp() {
    let root = outdir();
    if !root.join("data").is_dir() {
        println!("notice: outdir/ has no data; no engine was made");
        return;
    }
    // A file saved with gamma_ramp 1.0 loads back with it applied.
    let index = PerfOptions::find(b"gamma_ramp").expect("gamma_ramp");
    let mut saved = PerfOptions::default();
    saved.apply_changed();
    saved.options[index].value = 1.0;
    saved.apply_changed();
    let text = saved.save(&PerfDisplay {
        width: 1024,
        height: 768,
        color_bpp: 32,
        depth_bpp: 24,
    });
    let mut perf = PerfOptions::default();
    let applied = perf.load(Some(text), None).expect("the file loads");
    assert!(applied.contains(&index), "gamma_ramp applied by the load");
    let gamma = gamma_of_option(perf.options[index].applied).expect("a gamma");
    assert!((gamma - 2.0).abs() < f32::EPSILON);
    assert_eq!(gamma_of_option(-1.0), None, "below 0 applies nothing");

    // Full screen: the seed's ramp, then the option's.
    let mut full = engine(&root, true);
    assert_eq!(full.device().backend.gamma, Some(curve(DEFAULT_GAMMA)));
    full.apply_gamma(gamma);
    assert_eq!(full.device().backend.gamma, Some(curve(2.0)));
    assert!(full.device().gamma_enabled());

    // Windowed: the identity is presented; the device keeps the ramp.
    let mut windowed = engine(&root, false);
    windowed.apply_gamma(gamma);
    assert_eq!(windowed.device().backend.gamma, Some(GammaRamp::default()));
    assert_eq!(
        windowed.device().gamma_ramp(1).copied(),
        Some(curve(2.0).red)
    );
    assert!(!windowed.device().gamma_enabled());
}
