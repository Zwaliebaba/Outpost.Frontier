//! The tick profile's overlay (`DrawClientTickProfile`,
//! `client_tick_profile.cpp`; work package P6.5): the last finished
//! client tick's sections over the picture, drawn by the engine at the end
//! of every frame's scene (`EndSceneHalf`) in a build with neuron-core's
//! feature `tick-profile` (decision O7). The other builds never make one.
//!
//! The label, digit and unit strings are kept: a changing value neither
//! lays out nor rasterizes a new text, and every digit takes the widest
//! one's cell, so the columns stand still.

use neuron_core::diag::tick_profile::{self, ClientTickSection};

use crate::render::ff::device::Backend;
use crate::render::stack::RenderStack;
use crate::text::font::string::{DrawOrigin, FontString, PaintCx};
use crate::text::font::{FontId, FontSystem};
use crate::ui::quad_batch::QuadBatcher;
use crate::ui::tree::Ui;
use crate::ui::win3d_immediate::{FfPipeline, QUERY_VIEWPORT, Win3dLayer};
use crate::ui::win3d_renderables::{font_atlas_key, prep_ui_overlay};

use super::Engine;
use super::scene_host::RenderSide;
use super::ui_host::StackTextures;

/// The glyphs a value is written with.
const CHARACTERS: &[u8; 12] = b"0123456789.-";
/// The overlay's distance from the surface's edges.
const MARGIN: f32 = 12.0;

/// `FClientTickOverlay`.
#[derive(Debug)]
pub(super) struct TickOverlay {
    labels: Vec<FontString>,
    digits: Vec<FontString>,
    units: FontString,
}

impl TickOverlay {
    /// The strings in the font "PlayerName", else "ListText", else
    /// "Normal"; `None` without "Normal".
    pub(super) fn new(sys: &mut FontSystem) -> Option<Self> {
        let normal = sys.find_font(b"Normal")?;
        let small = sys
            .find_font(b"PlayerName")
            .or_else(|| sys.find_font(b"ListText"))
            .unwrap_or(normal);
        Some(Self {
            labels: ClientTickSection::ALL
                .iter()
                .map(|section| string(sys, small, section.label()))
                .collect(),
            digits: CHARACTERS
                .iter()
                .map(|&c| string(sys, small, char::from(c).encode_utf8(&mut [0; 4])))
                .collect(),
            units: string(sys, small, "ms."),
        })
    }

    /// One row per section: its label, its value with one decimal and
    /// "ms.", on a surface of `surface` pixels.
    pub(super) fn draw(
        &mut self,
        sys: &mut FontSystem,
        cx: &mut PaintCx<'_>,
        surface: (f32, f32),
        milliseconds: &dyn Fn(ClientTickSection) -> f64,
    ) {
        let mut label_width = 0;
        for label in &mut self.labels {
            label_width = label_width.max(label.extent(sys, cx.pipeline).0);
        }
        let (mut cell_width, mut row_height) = (0, 0);
        for digit in &mut self.digits {
            let (width, height) = digit.extent(sys, cx.pipeline);
            cell_width = cell_width.max(width);
            row_height = row_height.max(height);
        }
        let mut text = |string: &mut FontString, x: f32, y: f32| {
            let mut origin = DrawOrigin {
                x,
                y,
                width: surface.0 - 2.0 * MARGIN,
                height: surface.1 - 2.0 * MARGIN,
                h_mode: 0,
                v_mode: 0,
            };
            string.draw_children(sys, cx, &mut origin, 0.0, 0.0);
        };
        let mut y = MARGIN;
        for (section, label) in ClientTickSection::ALL.iter().zip(&mut self.labels) {
            text(label, MARGIN, y);
            let mut x = MARGIN + label_width as f32 + 8.0;
            for character in format!("{:.1}", milliseconds(*section)).bytes() {
                if let Some(glyph) = CHARACTERS.iter().position(|&c| c == character) {
                    text(&mut self.digits[glyph], x, y);
                }
                x += cell_width as f32;
            }
            text(&mut self.units, x + 4.0, y);
            y += row_height as f32 + 2.0;
        }
    }
}

fn string(sys: &mut FontSystem, font: FontId, text: &str) -> FontString {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut string = FontString::new();
    string.set_font(sys, Some(font));
    string.set_text(sys, Some(&text));
    string
}

impl<B: Backend + 'static> Engine<B> {
    /// `DrawClientTickProfile`: nothing without the feature, nor before the
    /// first client tick, which has no times to show: the game's startup
    /// picture, and every frame of an engine a tool or a test drives. The
    /// C++ draws its zeros over the picture once it has the font.
    pub(super) fn draw_tick_profile(&mut self, side: &mut RenderSide<B>, ui: Option<&mut Ui>) {
        let Some(profile) = tick_profile::current().filter(|p| p.is_started()) else {
            return;
        };
        self.draw_tick_overlay(side, ui, &|section| profile.completed_ms(section));
    }

    /// The overlay's draw: what the font atlas still holds goes out first,
    /// the overlay is drawn white over the whole surface, and the viewport
    /// and the atlas's colour are put back.
    fn draw_tick_overlay(
        &mut self,
        side: &mut RenderSide<B>,
        ui: Option<&mut Ui>,
        milliseconds: &dyn Fn(ClientTickSection) -> f64,
    ) {
        let Some(sys) = ui.and_then(|ui| ui.fonts.as_mut()) else {
            return;
        };
        if self.tick_overlay.is_none() {
            self.tick_overlay = TickOverlay::new(sys);
        }
        let Some(overlay) = self.tick_overlay.as_mut() else {
            return;
        };
        let stack = &mut side.stack;
        flush_atlas(stack, &mut self.win3d, &mut self.quads);
        let saved = self.win3d.get_viewport(QUERY_VIEWPORT);
        let (width, height) = self.mode.back_buffer();
        let whole = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
        set_viewport(stack, &mut self.win3d, [0, 0, whole(width), whole(height)]);
        let colour = std::mem::replace(&mut sys.atlas.draw_color, 0xFFFF_FFFF);
        overlay.draw(
            sys,
            &mut PaintCx {
                pipeline: &mut StackTextures(&mut *stack),
                sink: &mut self.quads,
                text_enabled: self.options.get(super::options::TEXT) != 0,
            },
            (width as f32, height as f32),
            milliseconds,
        );
        flush_atlas(stack, &mut self.win3d, &mut self.quads);
        sys.atlas.draw_color = colour;
        if let Some(saved) = saved {
            set_viewport(stack, &mut self.win3d, saved);
        }
    }
}

/// `UiOverlayPrepPipeline`.
fn flush_atlas<B: Backend + 'static>(
    stack: &mut RenderStack<B>,
    layer: &mut Win3dLayer,
    quads: &mut QuadBatcher,
) {
    let shading = &mut stack.shading;
    let mut pipe = FfPipeline {
        device: &mut shading.device,
        handles: &shading.handles,
    };
    prep_ui_overlay(layer, &mut pipe, quads, font_atlas_key());
}

/// `Win3DSetViewportRect`.
fn set_viewport<B: Backend + 'static>(
    stack: &mut RenderStack<B>,
    layer: &mut Win3dLayer,
    [x, y, width, height]: [i32; 4],
) {
    let shading = &mut stack.shading;
    let mut pipe = FfPipeline {
        device: &mut shading.device,
        handles: &shading.handles,
    };
    layer.set_viewport_rect(&mut pipe, x, y, width, height);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineConfig;
    use crate::render::ff::device::RecordingBackend;
    use crate::render::texture::{Abilities, ContractPipeline};
    use crate::text::font::FontEnv;
    use crate::text::font::config::TrueTypeFont;
    use crate::text::font::fake::FakeBackend;
    use crate::text::font::quad::QuadRecorder;
    use crate::window::DisplayMode;

    fn fonts(names: &[&str]) -> Vec<TrueTypeFont> {
        names
            .iter()
            .map(|name| TrueTypeFont {
                nickname: name.as_bytes().to_vec(),
                font: b"Arial".to_vec(),
                fixed_height: 0.03,
            })
            .collect()
    }

    fn system(names: &[&str]) -> FontSystem {
        let env = FontEnv::new(800, 600);
        let mut sys = FontSystem::new(Box::new(FakeBackend::default()), env);
        assert_eq!(sys.load_fonts(&fonts(names)), names.len());
        sys
    }

    /// The overlay needs "Normal" and takes the smaller fonts before it.
    #[test]
    fn the_font_is_the_players_names_else_the_lists() {
        assert!(TickOverlay::new(&mut system(&["ListText", "PlayerName"])).is_none());
        for (names, used) in [
            (
                &["Normal", "ListText", "PlayerName"][..],
                b"PlayerName" as &[u8],
            ),
            (&["Normal", "ListText"][..], b"ListText"),
            (&["Normal"][..], b"Normal"),
        ] {
            let mut sys = system(names);
            let overlay = TickOverlay::new(&mut sys).expect("an overlay");
            assert_eq!(overlay.units.font(), sys.find_font(used));
        }
    }

    /// A row per section from (12, 12), 2 pixels between them, and the same
    /// place for every value's first digit whatever its label.
    #[test]
    fn a_row_per_section_with_its_value_in_fixed_cells() {
        let mut sys = system(&["Normal"]);
        let mut overlay = TickOverlay::new(&mut sys).expect("an overlay");
        sys.atlas.draw_color = 0xFFFF_FFFF;
        let mut pipeline = ContractPipeline::new(Abilities::default());
        let mut sink = QuadRecorder::default();
        let mut quads = |overlay: &mut TickOverlay, ms: f64| {
            let before = sink.records().len();
            overlay.draw(
                &mut sys,
                &mut PaintCx {
                    pipeline: &mut pipeline,
                    sink: &mut sink,
                    text_enabled: true,
                },
                (800.0, 600.0),
                &|_| ms,
            );
            sink.records()[before..]
                .iter()
                .filter(|q| q.color == 0xFFFF_FFFF)
                .map(|q| (q.x0, q.y0))
                .collect::<Vec<_>>()
        };
        // "1.2" has three glyphs, "12.3" four: the same rows, one more
        // glyph in each.
        let short = quads(&mut overlay, 1.24);
        let long = quads(&mut overlay, 12.34);
        assert_eq!(long.len() - short.len(), ClientTickSection::COUNT);
        let mut rows: Vec<f32> = short.iter().map(|q| q.1).collect();
        rows.dedup();
        assert_eq!(rows.len(), ClientTickSection::COUNT);
        assert!((rows[0] - 11.5).abs() < 0.01, "{}", rows[0]);
        // An 18-pixel font at 800 x 600.
        assert!(rows.windows(2).all(|r| (r[1] - r[0] - 20.0).abs() < 0.01));
        // The last four quads of a row are its digits and its unit.
        let digits = |quads: &[(f32, f32)]| -> Vec<f32> {
            let starts = rows.iter().map(|y| {
                let row: Vec<_> = quads.iter().filter(|q| q.1 == *y).collect();
                row[row.len() - 4].0
            });
            starts.collect()
        };
        let first = digits(&short);
        assert!(first.iter().all(|x| *x == first[0]), "{first:?}");
    }

    /// An engine over the recording backend; `name` keeps its scratch
    /// directory apart.
    fn engine(name: &str) -> (Engine<RecordingBackend>, std::path::PathBuf) {
        let data = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&data).expect("the scratch directory");
        let mut config = EngineConfig::new(
            &data,
            DisplayMode {
                width: 640,
                height: 480,
                fullscreen: false,
            },
        );
        config.font_backend = Some(Box::new(FakeBackend::default()));
        let engine = Engine::new(config, RecordingBackend::default()).expect("the engine");
        (engine, data)
    }

    /// Only a client tick's frame shows the profile (Gate G6.4: the tests
    /// that count an engine's draws hold with the feature too).
    #[test]
    fn the_overlay_waits_for_the_first_client_tick() {
        let (mut engine, data) = engine("tick-overlay-wait");
        let render = std::rc::Rc::clone(&engine.render);
        let mut side = render.borrow_mut();
        let mut ui = engine.ui.take().expect("the interface");
        let sys = ui.fonts.as_mut().expect("the fonts");
        assert_eq!(sys.load_fonts(&fonts(&["Normal"])), 1);
        let draws = side.stack.shading.device.draw_count;
        engine.draw_tick_profile(&mut side, Some(&mut ui));
        assert_eq!(side.stack.shading.device.draw_count, draws);
        let _tick = tick_profile::frame();
        engine.draw_tick_profile(&mut side, Some(&mut ui));
        assert_eq!(
            side.stack.shading.device.draw_count > draws,
            tick_profile::ENABLED
        );
        drop(side);
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Over a frame: the viewport and the font atlas's colour are put back.
    #[test]
    fn the_overlay_puts_the_viewport_and_the_colour_back() {
        let (mut engine, data) = engine("tick-overlay");
        let render = std::rc::Rc::clone(&engine.render);
        let mut side = render.borrow_mut();
        let mut ui = engine.ui.take().expect("the interface");
        let draws = side.stack.shading.device.draw_count;
        engine.draw_tick_overlay(&mut side, Some(&mut ui), &|_| 1.0);
        assert_eq!(
            side.stack.shading.device.draw_count, draws,
            "no font, no overlay"
        );

        let sys = ui.fonts.as_mut().expect("the fonts");
        assert_eq!(sys.load_fonts(&fonts(&["Normal"])), 1);
        sys.atlas.draw_color = 0xFF12_3456;
        set_viewport(&mut side.stack, &mut engine.win3d, [10, 20, 300, 200]);
        engine.draw_tick_overlay(&mut side, Some(&mut ui), &|_| 1.0);
        assert!(side.stack.shading.device.draw_count > draws);
        assert_eq!(
            engine.win3d.get_viewport(QUERY_VIEWPORT),
            Some([10, 20, 300, 200])
        );
        let sys = ui.fonts.as_ref().expect("the fonts");
        assert_eq!(sys.atlas.draw_color, 0xFF12_3456);
        drop(side);
        let _ = std::fs::remove_dir_all(&data);
    }
}
