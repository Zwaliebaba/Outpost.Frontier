//! The oracle runs' pictures and what their comparisons print
//! (`screenshot_set.rs`, `sky_tour.rs`).

use std::fs;
use std::path::{Path, PathBuf};

use neuron_core::image::{RgbImage, bmp};

/// The run's screenshot of the dump `label` (`shot_NNNN_<label>.bmp`).
pub fn shot(dir: &Path, label: &str) -> Option<PathBuf> {
    let suffix = format!("_{label}.bmp");
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("shot_") && n.ends_with(&suffix))
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

pub fn load(path: &Path) -> Result<RgbImage, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    bmp::decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// One region's comparison: its pixel count, the pixels whose largest
/// channel difference is above the metric's `t` (record 0004's 8), and the
/// mean signed difference per channel (port − C++; red, green, blue).
#[derive(Debug, PartialEq)]
pub struct RegionDiff {
    pub pixels: u32,
    pub off: u32,
    pub mean_signed: [f64; 3],
}

pub fn region_diff(
    cpp: &RgbImage,
    port: &RgbImage,
    x: (u32, u32),
    y: (u32, u32),
    t: u8,
) -> RegionDiff {
    let (mut pixels, mut off, mut sum) = (0u32, 0u32, [0i64; 3]);
    let w = cpp.width.min(port.width);
    let h = cpp.height.min(port.height);
    for py in y.0..=y.1.min(h.saturating_sub(1)) {
        for px in x.0..=x.1.min(w.saturating_sub(1)) {
            let (c, p) = (cpp.pixel(px, py), port.pixel(px, py));
            let mut largest = 0u8;
            for i in 0..3 {
                sum[i] += i64::from(p[i]) - i64::from(c[i]);
                largest = largest.max(p[i].abs_diff(c[i]));
            }
            pixels += 1;
            off += u32::from(largest > t);
        }
    }
    let n = f64::from(pixels.max(1));
    RegionDiff {
        pixels,
        off,
        mean_signed: sum.map(|v| v as f64 / n),
    }
}

/// The tiles a near-miss scene's report lists: square tiles of this side,
/// the worst first, at most this many.
pub const TILE: u32 = 64;
pub const TILES_LISTED: usize = 10;
/// A failing scene below this share of mismatched pixels lists its tiles.
pub const TILES_BELOW_SHARE: f64 = 5.0;

/// The worst tiles of a scene that misses the metric narrowly: each
/// `TILE`-square tile's off pixels (above record 0004's `t`) and mean
/// signed difference, the `TILES_LISTED` with the most off pixels, so the
/// report shows where the difference lies (G5.4's causes).
pub fn worst_tiles(name: &str, cpp: &RgbImage, port: &RgbImage) -> Vec<String> {
    let (w, h) = (cpp.width.min(port.width), cpp.height.min(port.height));
    let mut tiles = Vec::new();
    for ty in (0..h).step_by(TILE as usize) {
        for tx in (0..w).step_by(TILE as usize) {
            let (x1, y1) = ((tx + TILE).min(w) - 1, (ty + TILE).min(h) - 1);
            let d = region_diff(cpp, port, (tx, x1), (ty, y1), 8);
            if d.off > 0 {
                tiles.push((tx, x1, ty, y1, d));
            }
        }
    }
    tiles.sort_by(|a, b| b.4.off.cmp(&a.4.off).then((a.2, a.0).cmp(&(b.2, b.0))));
    tiles
        .iter()
        .take(TILES_LISTED)
        .map(|(x0, x1, y0, y1, d)| {
            format!(
                "{name} tile (x {x0}-{x1}, y {y0}-{y1}): {} of {} pixels off, mean port - C++ R {:+.2} G {:+.2} B {:+.2}",
                d.off, d.pixels, d.mean_signed[0], d.mean_signed[1], d.mean_signed[2]
            )
        })
        .collect()
}

/// The C++ shot, the port's and the difference side by side, as BGRA.
pub fn side_by_side(images: [&RgbImage; 3]) -> (u32, u32, Vec<u8>) {
    let (w, h) = (images[0].width, images[0].height);
    let mut bgra = Vec::with_capacity(w as usize * 3 * h as usize * 4);
    for y in 0..h {
        for image in images {
            for x in 0..w {
                let [r, g, b] = image.pixel(x, y);
                bgra.extend_from_slice(&[b, g, r, 255]);
            }
        }
    }
    (w * 3, h, bgra)
}
