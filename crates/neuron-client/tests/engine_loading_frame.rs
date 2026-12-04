//! P5.1: the loading screen's frame (`LoadingScreen::Update`), presented
//! from inside a load outside the engine's own frame: the black clear when
//! asked, the bar's draws through the interface's draw host and nothing
//! else of the interface, then the present; the engine's frame count does
//! not move.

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
