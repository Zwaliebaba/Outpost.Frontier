//! The interface's meshes give their files back (PT101): a control's mesh
//! holds the material entries of the file it loaded
//! (`ClientMeshHolderSetMaterials`) and releases them when it drops
//! (`ClientMeshHolderRelease`), so the next window's file loads its own
//! textures. The shipped interface has two textures named
//! `edgecolor.tgaagain4.tga`: the navigation map's frame line is 2 texels
//! wide, the offer box's 6.
//! Without the original data (`outdir/`) the tests print a notice and
//! return.

use std::fs;
use std::path::Path;

use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::ui::control::MeshLoader;
use neuron_client::window::DisplayMode;

const NAV_MAP: &[u8] = b"Interface\\NeuroNet\\NavMap\\NewNavMap\\nav_navmap_left.cmp";
const OFFER_BOX: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";
const FRAME_LINE: &[u8] = b"edgecolor.tgaagain4.tga";

/// The engine and its interface's mesh loader; `None` without the data.
fn engine() -> Option<(Engine<RecordingBackend>, Box<dyn MeshLoader>)> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let data = base.join("data");
    let (Ok(engine_ini), Ok(client_ini), true) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
        data.join("INTERFACE").is_dir(),
    ) else {
        println!("notice: outdir has no data: nothing to run");
        return None;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    let mut engine = Engine::new(config, RecordingBackend::default()).expect("the engine");
    let loader = engine
        .ui_mut()
        .and_then(|ui| ui.mesh_loader.take())
        .expect("the interface's mesh loader");
    Some((engine, loader))
}

/// The opaque texels in the first row of the library's frame line texture;
/// `None` when the library has none of that name.
fn line_width(engine: &Engine<RecordingBackend>) -> Option<usize> {
    let side = engine.render();
    let shading = &side.stack.shading;
    let record = shading.textures.find(FRAME_LINE)?;
    let number = shading.textures.record(record)?.handle;
    let texture = shading.handles.get(number)?;
    let texture = shading
        .device
        .textures
        .get(texture)
        .expect("a live texture");
    let row = &texture.level(0).expect("its first level")[..32 * 4];
    Some(
        row.as_chunks::<4>()
            .0
            .iter()
            .filter(|t| t[3] == 0xFF)
            .count(),
    )
}

/// PT101: the offer box after the map was opened and closed shows its own
/// frame line, not the map's.
#[test]
fn a_closed_windows_texture_does_not_stay_for_the_next() {
    let Some((engine, mut loader)) = engine() else {
        return;
    };
    assert_eq!(line_width(&engine), None, "no window has loaded it");
    let map = loader.load(NAV_MAP, b"").expect("the map's mesh");
    assert_eq!(line_width(&engine), Some(2), "the map's own");
    drop(map);
    assert_eq!(line_width(&engine), None, "gone with the map");
    let offer = loader.load(OFFER_BOX, b"").expect("the offer box's mesh");
    assert_eq!(line_width(&engine), Some(6), "the offer box's own");
    drop(offer);
}

/// While a window is open its texture is the one of that name, as the
/// texture library keeps the first (`LoadTextureRecord`).
#[test]
fn an_open_windows_texture_is_shared_by_its_name() {
    let Some((engine, mut loader)) = engine() else {
        return;
    };
    let map = loader.load(NAV_MAP, b"").expect("the map's mesh");
    let offer = loader.load(OFFER_BOX, b"").expect("the offer box's mesh");
    assert_eq!(line_width(&engine), Some(2));
    // The offer box's materials still use the record.
    drop(map);
    assert_eq!(line_width(&engine), Some(2));
    drop(offer);
    assert_eq!(line_width(&engine), None);
}

/// Opened again and again, a window leaves nothing behind: neither
/// textures nor buffers; a second mesh of the file outlives the first,
/// which holds its entries.
#[test]
fn an_interface_file_opened_again_leaves_nothing() {
    let Some((engine, mut loader)) = engine() else {
        return;
    };
    let textures = || engine.render().stack.shading.handles.len();
    let before = textures();
    let mut open = Vec::new();
    for _ in 0..3 {
        let first = loader.load(NAV_MAP, b"").expect("the mesh");
        let second = loader.load(NAV_MAP, b"").expect("the same archetype");
        open.push(textures());
        drop(first);
        assert!(second.radius(0) > 0.0);
        assert_eq!(line_width(&engine), Some(2), "still drawn by the second");
        drop(second);
        assert_eq!(textures(), before);
    }
    assert!(
        open[0] > before && open.iter().all(|&n| n == open[0]),
        "{open:?}"
    );
}

/// A mesh dropped while the interface's draw holds the render side gives
/// its file back at the next load.
#[test]
fn a_mesh_dropped_inside_the_draw_is_released_after_it() {
    let Some((engine, mut loader)) = engine() else {
        return;
    };
    let map = loader.load(NAV_MAP, b"").expect("the map's mesh");
    let side = engine.render();
    drop(map);
    drop(side);
    let offer = loader.load(OFFER_BOX, b"").expect("the offer box's mesh");
    assert_eq!(line_width(&engine), Some(6));
    drop(offer);
}

/// PT138: a mesh asked for while the interface's draw holds the render side
/// is there in the next frame, counted once however often it is asked for.
#[test]
fn a_mesh_asked_for_inside_the_draw_is_there_after_it() {
    let Some((engine, mut loader)) = engine() else {
        return;
    };
    let side = engine.render();
    for _ in 0..2 {
        assert!(loader.load(NAV_MAP, b"").is_none());
        assert!(loader.load_with_libraries(NAV_MAP, &[]).is_none());
        assert!(!loader.preload(NAV_MAP, b""));
    }
    drop(side);
    assert_eq!(engine.late_models(), 1);
    // As the engine does before the next interface draw.
    loader.load_late();
    let side = engine.render();
    assert!(loader.load(NAV_MAP, b"").is_some());
    drop(side);
    assert_eq!(engine.late_models(), 1);
    assert_eq!(line_width(&engine), Some(2));
}
