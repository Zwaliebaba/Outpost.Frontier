//! P5.1: the loading screen's frame (`LoadingScreen::Update`), presented
//! from inside a load outside the engine's own frame: the black clear when
//! asked, the bar's draws through the interface's draw host and nothing
//! else of the interface, then the present; the engine's frame count does
//! not move. The startup picture: the loading screen's image object drawn
//! in place of the clear, and `InitializeEngine`'s own two frames of it.

use std::any::Any;
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use neuron_client::engine::loading_frame::LoadingFrame;
use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::{ClearFlags, RecordingBackend};
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::ui::tree::{DrawHost, NodeId, Ui, VISIBLE, Widget};
use neuron_client::window::DisplayMode;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "outpost-loading-frame-{name}-{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn engine(data: &Path) -> Engine<RecordingBackend> {
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(data, mode);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    Engine::new(config, RecordingBackend::default()).expect("the engine")
}

/// A window that notes each of its draws.
struct Noted(Rc<RefCell<Vec<&'static str>>>, &'static str);

impl Widget for Noted {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn draw(&mut self, _ui: &mut Ui, _id: NodeId, _host: &mut dyn DrawHost) {
        self.0.borrow_mut().push(self.1);
    }
}

fn window(ui: &mut Ui, drawn: &Rc<RefCell<Vec<&'static str>>>, name: &'static str) -> NodeId {
    let id = ui.alloc(Some(Box::new(Noted(Rc::clone(drawn), name))));
    if let Some(n) = ui.node_mut(id) {
        n.flags |= VISIBLE;
    }
    id
}

#[test]
fn a_loading_frame_clears_draws_the_bar_alone_and_presents() {
    let data = scratch("bar");
    let mut engine = engine(&data);
    let drawn = Rc::new(RefCell::new(Vec::new()));
    let ui = engine.ui_mut().expect("the interface");
    let mesh = window(ui, &drawn, "mesh");
    let text = window(ui, &drawn, "text");
    let _other = window(ui, &drawn, "other");
    let frames = engine.frames();
    let presents = engine.device().backend.presents;
    let clears = engine.device().backend.clears.len();

    // The clear alone: black, target and depth, then the present.
    let report = engine.present_loading_frame(LoadingFrame {
        image: false,
        clear: true,
        bar: None,
    });
    assert!(report.presented);
    {
        let device = engine.device();
        assert_eq!(device.backend.presents, presents + 1);
        let clear = device.backend.clears.get(clears).expect("the clear");
        assert_eq!(clear.flags.0, ClearFlags::TARGET | ClearFlags::DEPTH);
        assert_eq!(clear.color, 0);
    }
    assert!(drawn.borrow().is_empty());

    // The bar: its mesh, then its caption; the other windows are not drawn,
    // and without the clear none is made.
    let clears = engine.device().backend.clears.len();
    let report = engine.present_loading_frame(LoadingFrame {
        image: false,
        clear: false,
        bar: Some((&[mesh, text], 0.25)),
    });
    assert!(report.presented);
    assert_eq!(*drawn.borrow(), ["mesh", "text"]);
    assert_eq!(engine.device().backend.presents, presents + 2);
    assert!(
        engine.device().backend.clears[clears..]
            .iter()
            .all(|c| c.flags.0 & ClearFlags::TARGET == 0),
        "no target clear"
    );
    assert_eq!(engine.frames(), frames, "not a client frame");
    let _ = fs::remove_dir_all(&data);
}

/// A 32-bit TGA of `width` by `height` with every pixel `argb`.
fn tga_32(width: u16, height: u16, argb: u32) -> Vec<u8> {
    let mut b = vec![0u8; 0x12];
    b[2] = 2;
    b[0xC..0xE].copy_from_slice(&width.to_le_bytes());
    b[0xE..0x10].copy_from_slice(&height.to_le_bytes());
    b[0x10] = 32;
    b[0x11] = 8;
    for _ in 0..u32::from(width) * u32::from(height) {
        b.extend_from_slice(&argb.to_le_bytes());
    }
    b
}

/// The shipped data path: `data/...` under the data root does not exist,
/// so the loading picture does not load; a frame with the image object
/// set then makes no clear, though the clear is on, and draws nothing; the
/// startup picture presents no frame.
#[test]
fn an_image_object_without_its_picture_draws_no_clear() {
    let data = scratch("no-picture");
    let mut engine = engine(&data);
    let name = b"data/Interface/Intro/images/startupscreen.tga";
    assert!(!engine.load_loading_image(b"", name));
    assert!(!engine.has_loading_image());
    let presents = engine.device().backend.presents;
    assert_eq!(engine.present_startup_picture(b"", name, 2), 0);
    assert_eq!(engine.device().backend.presents, presents);

    let clears = engine.device().backend.clears.len();
    let draws = engine.device().backend.draws.len();
    let report = engine.present_loading_frame(LoadingFrame {
        image: true,
        clear: true,
        bar: None,
    });
    assert!(report.presented);
    assert_eq!(report.draws, 0);
    let device = engine.device();
    assert_eq!(device.backend.presents, presents + 1);
    assert!(
        device.backend.clears[clears..]
            .iter()
            .all(|c| c.flags.0 & ClearFlags::TARGET == 0),
        "no target clear"
    );
    assert_eq!(device.backend.draws.len(), draws);
    let _ = fs::remove_dir_all(&data);
}

/// With the picture under the data root: the loading frame draws its quad
/// in place of the clear, and the startup picture presents its two frames,
/// each cleared to opaque black and drawing the picture; the loading
/// picture is released on request.
#[test]
fn a_loaded_picture_is_drawn_in_place_of_the_clear() {
    let data = scratch("picture");
    let dir = data
        .join("data")
        .join("Interface")
        .join("Intro")
        .join("images");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("startupscreen.tga"), tga_32(8, 4, 0xFF00_80FF)).unwrap();
    let name = b"data/Interface/Intro/images/startupscreen.tga";
    let mut engine = engine(&data);

    let presents = engine.device().backend.presents;
    let clears = engine.device().backend.clears.len();
    let draws = engine.device().backend.draws.len();
    assert_eq!(engine.present_startup_picture(b"", name, 2), 2);
    {
        let device = engine.device();
        assert_eq!(device.backend.presents, presents + 2);
        let made: Vec<_> = device.backend.clears[clears..]
            .iter()
            .filter(|c| c.flags.0 & ClearFlags::TARGET != 0)
            .collect();
        assert_eq!(made.len(), 2);
        assert!(made.iter().all(|c| c.color == 0xFF00_0000));
        let quads: Vec<_> = device.backend.draws[draws..]
            .iter()
            .filter(|d| d.fvf.0 == 0x1C4)
            .collect();
        assert_eq!(quads.len(), 2, "one picture quad a frame");
    }
    assert!(!engine.has_loading_image(), "the stack picture is its own");

    assert!(engine.load_loading_image(b"", name));
    assert!(engine.has_loading_image());
    let clears = engine.device().backend.clears.len();
    let report = engine.present_loading_frame(LoadingFrame {
        image: true,
        clear: true,
        bar: None,
    });
    assert!(report.presented);
    assert_eq!(report.draws, 1);
    assert!(
        engine.device().backend.clears[clears..]
            .iter()
            .all(|c| c.flags.0 & ClearFlags::TARGET == 0),
        "no target clear"
    );
    engine.release_loading_image();
    assert!(!engine.has_loading_image());
    let _ = fs::remove_dir_all(&data);
}
