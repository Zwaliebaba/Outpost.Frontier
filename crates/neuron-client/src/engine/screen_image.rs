//! The engine's full-screen picture (`Image`, `image.cpp`, the
//! reference's `Client\Interface\Intro.cpp`): a TGA held in a
//! [`BigImage`] and drawn over the whole surface in the frame's draw phase,
//! after the scene and before the interface's depth clear. The intro menu's
//! logo is the one user in the port (`IntroFocus +0x210`, loaded by
//! `IntroFocus::Init`, drawn by `MenuStateDriverUpdate` between
//! `DrawClientLocation` and `ClearWin3DBuffers(0x100)`, released by
//! `Destroy`).
//!
//! [`Engine::load_screen_image`] is `Image::Load`: a name whose extension
//! is `bmp` goes to `LoadBmp` (`LoadImageA`), which the port does not have
//! (divergence D1108); anything else to `LoadTga`, which reads the file
//! under the data root's directory `dir` (the intro configuration's
//! `TgaPath`), takes the format from the header ([`tga_layout`]) and makes
//! the big image from the pixels after the header as they are. An image
//! already loaded stays. [`Engine::draw_screen_image`] asks the next frame
//! to draw it (`Image::Draw`): nothing without an image; else the 2D
//! projection, seven render states saved and forced (no culling, depth
//! test `ALWAYS`, no depth write or test, `SRCALPHA` / `INVSRCALPHA`
//! blending on), the two texture stages' tables, the image's alpha 1 and
//! white colour, and its tiles drawn as screen quads of the "image" list
//! over [`screen_image_dest`] (`ScreenQuadDrawBigImageTile`, whose flush
//! blends them by their alpha), then the seven states restored in reverse
//! order.

use neuron_core::image::PixelFormat;

use crate::render::ff::device::Backend;
use crate::render::texture::big_image::{BigImage, BigImageDesc, Rect};
use crate::ui::quad_batch::QuadDevice;
use crate::ui::widescreen::{Surface, equivalent_surface_width};
use crate::ui::win3d_immediate::FfPipeline;

use super::Engine;
use super::scene_host::RenderSide;
use super::ui_host::StackTextures;

/// Where `Image::Draw` puts its 4:3 picture on a wider surface
/// (`ImageSetWidescreenAlign`, port-only widescreen support of the
/// reference build).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageAlign {
    /// Against the left edge (-1: the main menu's logo).
    Left,
    /// Centred (0, the default).
    #[default]
    Centre,
    /// Against the right edge (+1).
    Right,
}

/// The seven render states `Image::Draw` saves and forces, in order:
/// `CULLMODE` none, `ZFUNC` always, `ZWRITEENABLE` off, `ZENABLE` off,
/// `SRCBLEND` `SRCALPHA`, `DESTBLEND` `INVSRCALPHA`, `ALPHABLENDENABLE` on.
const IMAGE_STATES: [(u32, u32); 7] = [
    (0x16, 1),
    (0x17, 8),
    (0x0E, 0),
    (7, 0),
    (0x13, 5),
    (0x14, 6),
    (0x1B, 1),
];

/// The stage tables `kImageStage0` and `kImageStage1` (type, value), set
/// and not restored.
const IMAGE_STAGE_0: [(u32, u32); 6] = [(1, 4), (2, 2), (3, 0), (4, 4), (5, 2), (6, 0)];
const IMAGE_STAGE_1: [(u32, u32); 6] = [(1, 1), (2, 2), (3, 1), (4, 1), (5, 2), (6, 1)];

/// `ClearWin3DBuffers(0x4100)`'s colour after the startup picture's
/// `Win3DSetPipelineClearColor(0, 0, 0, 1)`: opaque black.
const CLEAR_OPAQUE_BLACK: u32 = 0xFF00_0000;

/// What `LoadTga` reads of a TGA: the pixels' format, size and pitch and
/// where they start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TgaLayout {
    pub format: PixelFormat,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    /// The pixels' offset in the file.
    pub offset: usize,
}

/// `LoadTga`'s header reading: the format (8-bit colour-mapped, 16-bit
/// 5:5:5, 8-bit grey, 32-bit with alpha, else 24-bit); a format under 32
/// bits per pixel is refused (`None`). The width and height are the
/// header's signed shorts, the pitch four bytes a pixel, and the pixels
/// follow the header and its id field (and, for a colour-mapped image,
/// three bytes for each palette entry and six more, as the reference
/// computes it). No run-length data is decoded and no origin flag read, as
/// in the reference. A file shorter than its header or pixels is refused,
/// where the reference reads past its mapping.
#[must_use]
pub fn tga_layout(bytes: &[u8]) -> Option<TgaLayout> {
    let header = bytes.get(..0x12)?;
    let kind = header[2] & 7;
    let short = |at: usize| i16::from_le_bytes([header[at], header[at + 1]]);
    // `TgaHasAlpha`: the colour map's entry size for a colour-mapped
    // image, else the pixel depth; 32 bits is 8 alpha bits.
    let depth = if kind == 1 { header[7] } else { header[0x10] };
    let alpha = depth == 0x20;
    let bits_per_pixel = if kind == 1 && header[1] == 1 {
        8
    } else if header[0x10] == 0x10 {
        16
    } else if kind == 3 {
        8
    } else if alpha {
        32
    } else {
        24
    };
    if bits_per_pixel < 32 {
        return None;
    }
    let width = i32::from(short(0xC));
    let height = i32::from(short(0xE));
    let pitch = 4i32.wrapping_mul(width);
    // `TgaPaletteEntries`: the first entry and the map's length for a
    // colour-mapped image, 0x100 for grey, else none.
    let offset = if kind == 1 {
        let entries = i32::from(short(5)) + i32::from(short(3));
        i64::from(header[0]) + 3 * (i64::from(entries) + 6)
    } else {
        i64::from(header[0]) + 0x12
    };
    let offset = usize::try_from(offset).ok()?;
    let (width, height, pitch) = (
        u32::try_from(width).ok()?,
        u32::try_from(height).ok()?,
        u32::try_from(pitch).ok()?,
    );
    let size = (pitch as usize).checked_mul(height as usize)?;
    if bytes.len() < offset.checked_add(size)? {
        return None;
    }
    Some(TgaLayout {
        format: PixelFormat::A8R8G8B8,
        width,
        height,
        pitch,
        offset,
    })
}

/// `Image::Draw`'s destination: the whole surface, top at its height and
/// bottom at 0; on a surface wider than 4:3 a picture of the 4:3 width
/// (rounded) at `align`'s edge or centred.
#[must_use]
pub fn screen_image_dest(surface: &Surface, align: ImageAlign) -> Rect {
    if !surface.widescreen {
        return Rect {
            left: 0,
            top: surface.height,
            right: surface.width,
            bottom: 0,
        };
    }
    #[allow(clippy::cast_possible_truncation)]
    let image_width = (equivalent_surface_width(surface) + 0.5) as i32;
    let spare = surface.width.wrapping_sub(image_width);
    let left = match align {
        ImageAlign::Left => 0,
        ImageAlign::Right => spare,
        ImageAlign::Centre => spare / 2,
    };
    Rect {
        left,
        top: surface.height,
        right: left.wrapping_add(image_width),
        bottom: 0,
    }
}

/// The engine's picture and the next frame's draw request.
#[derive(Debug, Default)]
pub(super) struct ScreenImage {
    image: Option<BigImage>,
    /// The alignment the next frame draws the picture with.
    draw: Option<ImageAlign>,
    /// The loading screen's own picture (`LoadingScreen +0x04`'s), drawn
    /// by its frames ([`super::loading_frame`]).
    loading: Option<BigImage>,
}

impl<B: Backend + 'static> Engine<B> {
    /// `Image::Load(name)` with the picture's directory `dir` under the
    /// data root (`TgaPath`): true when a picture is loaded, or was
    /// already. A `.bmp` name is not loaded (D1108); a TGA that does not
    /// open, is under 32 bits per pixel or whose big image is not made
    /// leaves none.
    pub fn load_screen_image(&mut self, dir: &[u8], name: &[u8]) -> bool {
        if self.screen_image.image.is_some() {
            return true;
        }
        match self.load_big_image(dir, name) {
            Some(image) => {
                self.screen_image.image = Some(image);
                true
            }
            None => false,
        }
    }

    /// `Image::Load`'s picture as a big image: none for a `.bmp` name
    /// (D1108), a file that does not open or is not a 32-bit TGA, or a
    /// big image that is not made (with the reference's notice).
    fn load_big_image(&mut self, dir: &[u8], name: &[u8]) -> Option<BigImage> {
        let extension = name
            .iter()
            .rposition(|&b| b == b'.')
            .map(|dot| &name[dot + 1..]);
        if extension.is_some_and(|e| e.eq_ignore_ascii_case(b"bmp")) {
            self.notices
                .push("a .bmp screen image is not loaded (D1108)".to_owned());
            return None;
        }
        let data = self.data.as_ref()?;
        let path = [dir, name].concat();
        let file = data.read_file(&path).ok()?;
        let layout = tga_layout(&file.data)?;
        let desc = BigImageDesc {
            src_format: PixelFormat::A8R8G8B8,
            dst_format: layout.format,
            pixels: &file.data[layout.offset..],
            width: layout.width,
            height: layout.height,
            pitch: layout.pitch,
        };
        let mut side = self.render.borrow_mut();
        let formats = side.stack.shading.textures.format_maps().clone();
        let made = BigImage::create(&desc, &formats, &mut StackTextures(&mut side.stack));
        drop(side);
        match made {
            Ok(image) => Some(image),
            Err(_) => {
                self.notices.push(
                    "Failed to create a BigImage from an image source! (the screen image)"
                        .to_owned(),
                );
                None
            }
        }
    }

    /// `Image::Release` of a big image: its textures destroyed.
    fn destroy_big_image(&mut self, mut image: BigImage) {
        let mut side = self.render.borrow_mut();
        image.destroy(&mut StackTextures(&mut side.stack));
    }

    /// `LoadingScreenSetImage(name)`'s load: the loading screen's picture
    /// (any earlier one destroyed first) read as [`Engine::load_screen_image`]
    /// reads, from the data root's directory `dir`. Whether it loaded.
    pub fn load_loading_image(&mut self, dir: &[u8], name: &[u8]) -> bool {
        self.release_loading_image();
        self.screen_image.loading = self.load_big_image(dir, name);
        self.screen_image.loading.is_some()
    }

    /// `LoadingScreenReleaseImage`'s release: the loading screen's picture
    /// destroyed.
    pub fn release_loading_image(&mut self) {
        if let Some(image) = self.screen_image.loading.take() {
            self.destroy_big_image(image);
        }
    }

    /// Whether the loading screen has a picture.
    #[must_use]
    pub fn has_loading_image(&self) -> bool {
        self.screen_image.loading.is_some()
    }

    /// `InitializeEngine`'s startup picture (a stack `Image` of its own):
    /// loaded from the data root's directory `dir`, then, when it loaded,
    /// `frames` whole frames each begun, cleared
    /// (`Win3DSetPipelineClearColor(0, 0, 0, 1)`, `ClearWin3DBuffers(0x4100)`),
    /// the picture drawn, ended and presented; last the picture released.
    /// The frames presented.
    pub fn present_startup_picture(&mut self, dir: &[u8], name: &[u8], frames: usize) -> usize {
        let Some(mut image) = self.load_big_image(dir, name) else {
            return 0;
        };
        for _ in 0..frames {
            let render = std::rc::Rc::clone(&self.render);
            let mut side = render.borrow_mut();
            super::loading_frame::begin_loading_frame(&mut side, Some(CLEAR_OPAQUE_BLACK));
            self.draw_big_image(&mut side, &mut image, ImageAlign::Centre, None);
            let _ = super::frame::flush_quads(&mut self.quads, &mut side.stack.shading);
            let mut ui = self.ui.take();
            self.end_loading_frame(&mut side, ui.as_mut());
            self.ui = ui;
        }
        self.destroy_big_image(image);
        frames
    }

    /// `Image::Release`: the picture's textures destroyed.
    pub fn release_screen_image(&mut self) {
        if let Some(image) = self.screen_image.image.take() {
            self.destroy_big_image(image);
        }
        self.screen_image.draw = None;
    }

    /// Whether a picture is loaded.
    #[must_use]
    pub fn has_screen_image(&self) -> bool {
        self.screen_image.image.is_some()
    }

    /// `Image::Draw` in the next frame, between the scene and the
    /// interface's depth clear; nothing is drawn without a picture.
    pub fn draw_screen_image(&mut self, align: ImageAlign) {
        self.screen_image.draw = Some(align);
    }

    /// The frame's `Image::Draw` when one was asked for: the tiles drawn.
    pub(super) fn screen_image_pass(&mut self, side: &mut RenderSide<B>) -> usize {
        let Some(align) = self.screen_image.draw.take() else {
            return 0;
        };
        let Some(mut image) = self.screen_image.image.take() else {
            return 0;
        };
        let tiles = self.draw_big_image(side, &mut image, align, None);
        self.screen_image.image = Some(image);
        tiles
    }

    /// The loading frame's `Screen->Draw()`: the loading screen's picture
    /// drawn over `surface` (the interface's, else the back buffer's) and
    /// its quads flushed; nothing without one.
    pub(super) fn loading_image_pass(
        &mut self,
        side: &mut RenderSide<B>,
        surface: Option<Surface>,
    ) -> usize {
        let Some(mut image) = self.screen_image.loading.take() else {
            return 0;
        };
        let tiles = self.draw_big_image(side, &mut image, ImageAlign::Centre, surface);
        self.screen_image.loading = Some(image);
        let _ = super::frame::flush_quads(&mut self.quads, &mut side.stack.shading);
        tiles
    }

    /// `Image::Draw` of `image` (see the module documentation): the tiles
    /// drawn.
    fn draw_big_image(
        &mut self,
        side: &mut RenderSide<B>,
        image: &mut BigImage,
        align: ImageAlign,
        surface: Option<Surface>,
    ) -> usize {
        let surface = surface.or_else(|| self.ui.as_ref().map(|ui| ui.camera.surface));
        let surface = surface.unwrap_or_else(|| {
            let (w, h) = self.mode.back_buffer();
            Surface::new(
                i32::try_from(w).unwrap_or(i32::MAX),
                i32::try_from(h).unwrap_or(i32::MAX),
            )
        });
        let shading = &mut side.stack.shading;
        let mut pipe = FfPipeline {
            device: &mut shading.device,
            handles: &shading.handles,
        };
        self.win3d.set_ortho_2d(&mut pipe);
        let mut saved = Vec::with_capacity(IMAGE_STATES.len());
        for (state, value) in IMAGE_STATES {
            saved.push((state, pipe.render_state(state)));
            pipe.set_render_state(state, value);
        }
        for (ty, value) in IMAGE_STAGE_0 {
            pipe.set_stage_state(0, ty, value);
        }
        for (ty, value) in IMAGE_STAGE_1 {
            pipe.set_stage_state(1, ty, value);
        }
        let _ = image.set_alpha(1.0);
        image.set_color([1.0, 1.0, 1.0]);
        let (_, tiles) = image.draw(None, screen_image_dest(&surface, align));
        for tile in &tiles {
            self.quads.draw_big_image_tile(
                &mut self.win3d,
                &mut pipe,
                tile.handle,
                tile.color,
                tile.dest,
                tile.uv,
            );
        }
        for (state, value) in saved.into_iter().rev() {
            pipe.set_render_state(state, value);
        }
        tiles.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A TGA header of type `kind` with the depth and size, then `extra`
    /// bytes.
    fn tga(kind: u8, depth: u8, width: i16, height: i16, extra: usize) -> Vec<u8> {
        let mut b = vec![0u8; 0x12];
        b[2] = kind;
        b[0xC..0xE].copy_from_slice(&width.to_le_bytes());
        b[0xE..0x10].copy_from_slice(&height.to_le_bytes());
        b[0x10] = depth;
        b.resize(0x12 + extra, 0x7F);
        b
    }

    #[test]
    fn only_a_32_bit_tga_is_taken() {
        let layout = tga_layout(&tga(2, 32, 3, 2, 24)).expect("32 bits");
        assert_eq!(
            layout,
            TgaLayout {
                format: PixelFormat::A8R8G8B8,
                width: 3,
                height: 2,
                pitch: 12,
                offset: 0x12,
            }
        );
        assert_eq!(tga_layout(&tga(2, 24, 3, 2, 18)), None);
        assert_eq!(tga_layout(&tga(2, 16, 3, 2, 12)), None);
        assert_eq!(tga_layout(&tga(3, 32, 3, 2, 24)), None, "grey is 8 bits");
        assert_eq!(tga_layout(&tga(2, 32, 3, 2, 23)), None, "short pixels");
        assert_eq!(tga_layout(&[]), None, "no header");
    }

    #[test]
    fn the_id_field_moves_the_pixels() {
        let mut bytes = tga(2, 32, 1, 1, 9);
        bytes[0] = 5;
        assert_eq!(tga_layout(&bytes).map(|l| l.offset), Some(0x17));
    }

    #[test]
    fn the_picture_covers_the_surface_or_its_4_3_part_at_the_left() {
        let s = Surface::new(800, 600);
        let whole = Rect {
            left: 0,
            top: 600,
            right: 800,
            bottom: 0,
        };
        assert_eq!(screen_image_dest(&s, ImageAlign::Left), whole);
        assert_eq!(screen_image_dest(&s, ImageAlign::Centre), whole);
        let wide = Surface::new(1920, 1080);
        assert_eq!(
            screen_image_dest(&wide, ImageAlign::Left),
            Rect {
                left: 0,
                top: 1080,
                right: 1440,
                bottom: 0,
            }
        );
        assert_eq!(screen_image_dest(&wide, ImageAlign::Centre).left, 240);
        assert_eq!(screen_image_dest(&wide, ImageAlign::Right).left, 480);
        let plain = Surface {
            widescreen: false,
            ..wide
        };
        assert_eq!(screen_image_dest(&plain, ImageAlign::Left).right, 1920);
    }
}
