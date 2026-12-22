//! D290: GDI's antialiased glyphs beside DirectWrite's, pixel by pixel.
//!
//! `Oracle.exe gdi-fonts` (`CppSource/Oracle/oracle_gdi_fonts.cpp`) draws the
//! strings of `tests/fixtures/oracle/gdi_glyphs.list` with GDI, as the
//! reference's font atlas does, and writes the five-bit pixels to
//! `gdi_glyphs.jsonl`. The measurement here draws the same strings with
//! every rasterisation of DirectWrite's and prints how many pixels differ:
//! with the client's rasterisation and with the closest one, each with its
//! own levels and with the table of levels that fits GDI's best. Strings
//! GDI drew without antialiasing (a font's `gasp` table asks for that at
//! some sizes) are counted apart. It judges nothing; what to do about the difference is decision T3's owner's.
//!
//! It runs in CI's oracle job, on the machine that drew GDI's glyphs, with
//! `OUTPOST_GDI_GLYPHS` naming the file. Without it, it prints a notice and
//! returns.

/// Five-bit levels of a channel.
const LEVELS: usize = 32;

/// The eight-bit coverage a five-bit level stands for.
#[cfg_attr(not(windows), allow(dead_code))]
fn widen(level: u8) -> u8 {
    (level << 3) | (level >> 2)
}

/// How two drawings of a string differ, over the pixels either one covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Difference {
    lit: u64,
    differing: u64,
    /// The five-bit steps between them, summed.
    steps: u64,
}

impl Difference {
    /// `count` pixels of GDI's level `gdi` where DirectWrite has `coverage`,
    /// drawn as the level `ours`.
    fn add(&mut self, gdi: u8, coverage: u8, ours: u8, count: u64) {
        if gdi == 0 && coverage == 0 && ours == 0 {
            return;
        }
        self.lit += count;
        if gdi != ours {
            self.differing += count;
            self.steps += count * u64::from(gdi.abs_diff(ours));
        }
    }

    #[cfg(windows)]
    fn plus(&mut self, other: Difference) {
        self.lit += other.lit;
        self.differing += other.differing;
        self.steps += other.steps;
    }
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let lit = self.lit.max(1) as f64;
        write!(
            f,
            "{:5.1} % of {} differ, {:.2} steps a pixel",
            self.differing as f64 * 100.0 / lit,
            self.lit,
            self.steps as f64 / lit
        )
    }
}

/// How often each GDI level stands where DirectWrite has each coverage.
#[derive(Clone)]
struct Joint(Vec<[u64; LEVELS]>);

impl Joint {
    fn new() -> Joint {
        Joint(vec![[0; LEVELS]; 256])
    }

    fn count(&mut self, coverage: &[u8], gdi: &[u8]) {
        for (&c, &g) in coverage.iter().zip(gdi) {
            self.0[usize::from(c)][usize::from(g)] += 1;
        }
    }

    /// The table that takes each coverage to the GDI level with the fewest
    /// steps left (the median); a coverage never seen keeps its own level.
    fn curve(&self) -> Curve {
        let mut table = Curve::own();
        for (coverage, row) in self.0.iter().enumerate() {
            let total: u64 = row.iter().sum();
            let mut below = 0;
            for (level, &n) in row.iter().enumerate() {
                below += n;
                if total != 0 && below * 2 >= total {
                    table.0[coverage] = level as u8;
                    break;
                }
            }
        }
        table
    }

    fn difference(&self, curve: &Curve) -> Difference {
        let mut out = Difference::default();
        for (coverage, row) in self.0.iter().enumerate() {
            for (level, &n) in row.iter().enumerate() {
                out.add(level as u8, coverage as u8, curve.0[coverage], n);
            }
        }
        out
    }
}

/// `coverage` moved by whole pixels; what comes in from outside is empty.
#[cfg_attr(not(windows), allow(dead_code))]
fn moved(coverage: &[u8], width: usize, dx: isize, dy: isize) -> Vec<u8> {
    let rows = coverage.len() / width.max(1);
    let mut out = vec![0; coverage.len()];
    for y in 0..rows {
        for x in 0..width {
            let from = (x.checked_add_signed(-dx), y.checked_add_signed(-dy));
            if let (Some(fx), Some(fy)) = from
                && fx < width
                && fy < rows
            {
                out[y * width + x] = coverage[fy * width + fx];
            }
        }
    }
    out
}

/// Each `scale` x `scale` block of `fine` as one pixel, its mean.
#[cfg_attr(not(windows), allow(dead_code))]
fn averaged(fine: &[u8], width: usize, scale: usize) -> Vec<u8> {
    let (wide, rows) = (width * scale, fine.len() / (width * scale).max(1) / scale);
    let samples = (scale * scale) as u32;
    let mut out = Vec::with_capacity(width * rows);
    for y in 0..rows {
        for x in 0..width {
            let sum: u32 = (0..scale)
                .flat_map(|j| (0..scale).map(move |i| (i, j)))
                .map(|(i, j)| u32::from(fine[(y * scale + j) * wide + x * scale + i]))
                .sum();
            out.push(((sum + samples / 2) / samples) as u8);
        }
    }
    out
}

/// A 24-bit BMP file of gray `pixels`, top row first.
#[cfg_attr(not(windows), allow(dead_code))]
fn bitmap_file(width: usize, pixels: &[u8]) -> Vec<u8> {
    let height = pixels.len() / width.max(1);
    let stride = (width * 3).next_multiple_of(4);
    let size = stride * height;
    let word = |v: usize| u32::try_from(v).expect("a small picture").to_le_bytes();
    let mut out = b"BM".to_vec();
    for v in [54 + size, 0, 54, 40, width, height] {
        out.extend(word(v));
    }
    out.extend([1, 0, 24, 0]);
    out.extend(word(0));
    out.extend(word(size));
    out.extend([0; 16]);
    for row in pixels.chunks_exact(width).rev() {
        let start = out.len();
        out.extend(row.iter().flat_map(|&v| [v, v, v]));
        out.resize(start + stride, 0);
    }
    out
}

/// The five-bit level of each coverage.
#[derive(Clone)]
struct Curve([u8; 256]);

impl Curve {
    /// The top five bits, as the atlas takes them.
    fn own() -> Curve {
        let mut table = [0; 256];
        for (coverage, level) in table.iter_mut().enumerate() {
            *level = (coverage >> 3) as u8;
        }
        Curve(table)
    }
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pattern = format!("\"{key}\":\"");
    let start = line.find(&pattern)? + pattern.len();
    let end = line[start..].find('"')? + start;
    Some(&line[start..end])
}

/// A string as GDI drew it.
#[derive(Clone, Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Drawn {
    face: String,
    height: i32,
    weight: i32,
    italic: bool,
    /// Red, green, blue.
    colour: [u8; 3],
    text: String,
    text_face: String,
    extent: (i32, i32),
    width: u32,
    rows: u32,
    levels8: String,
    /// Five-bit red, green and blue, row by row.
    channels: [Vec<u8>; 3],
}

impl Drawn {
    /// Whether GDI drew every pixel fully or not at all.
    fn aliased(&self) -> bool {
        self.levels8.split(' ').count() <= 2
    }
}

fn pair(text: &str) -> Option<(i32, i32)> {
    let (a, b) = text.split_once(' ')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn channel(text: &str, width: u32, rows: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for row in text.split(' ') {
        if row.len() != width as usize {
            return None;
        }
        for digit in row.chars() {
            out.push(digit.to_digit(32)? as u8);
        }
    }
    (out.len() == width as usize * rows as usize).then_some(out)
}

fn drawn(line: &str) -> Option<Drawn> {
    let (width, rows) = pair(field(line, "size")?)?;
    let (width, rows) = (u32::try_from(width).ok()?, u32::try_from(rows).ok()?);
    let red = channel(field(line, "red")?, width, rows)?;
    let other = |key| match field(line, key) {
        Some(text) => channel(text, width, rows),
        None => Some(red.clone()),
    };
    let (green, blue) = (other("green")?, other("blue")?);
    let colour = u32::from_str_radix(field(line, "colour")?, 16).ok()?;
    let [_, r, g, b] = colour.to_be_bytes();
    Some(Drawn {
        face: field(line, "face")?.to_owned(),
        height: field(line, "height")?.parse().ok()?,
        weight: field(line, "weight")?.parse().ok()?,
        italic: field(line, "italic")? == "1",
        colour: [r, g, b],
        text: field(line, "text")?.to_owned(),
        text_face: field(line, "text_face")?.to_owned(),
        extent: pair(field(line, "extent")?)?,
        width,
        rows,
        levels8: field(line, "levels8")?.to_owned(),
        channels: [red, green, blue],
    })
}

#[test]
fn a_record_reads_back() {
    let line = concat!(
        "{\"case\":\"0\",\"face\":\"Agency FB\",\"height\":\"2\",\"weight\":\"700\",\"italic\":\"0\",",
        "\"colour\":\"87c3e0\",\"text\":\"i\",\"text_face\":\"Arial\",\"extent\":\"3 2\",",
        "\"size\":\"3 2\",\"levels8\":\"0:4 135:2\",\"red\":\"0gv v00\",\"blue\":\"001 200\"}"
    );
    let d = drawn(line).expect("a record");
    assert_eq!(d.colour, [135, 195, 224]);
    assert_eq!((d.width, d.rows, d.extent), (3, 2, (3, 2)));
    assert_eq!(d.channels[0], [0, 16, 31, 31, 0, 0]);
    assert_eq!(d.channels[1], d.channels[0]);
    assert_eq!(d.channels[2], [0, 0, 1, 2, 0, 0]);
    assert_eq!((d.weight, d.italic, d.text.as_str()), (700, false, "i"));
    assert!(d.aliased());
    // A row of the wrong width is no record.
    assert!(drawn(&line.replace("0gv", "0g")).is_none());
}

#[test]
fn pixels_move_shrink_and_become_a_file() {
    let coverage = [1, 2, 3, 4, 5, 6];
    assert_eq!(moved(&coverage, 3, 1, 0), [0, 1, 2, 0, 4, 5]);
    assert_eq!(moved(&coverage, 3, -1, 1), [0, 0, 0, 2, 3, 0]);
    assert_eq!(moved(&coverage, 3, 0, 0), coverage);
    let fine = [255, 255, 0, 0, 255, 0, 0, 0];
    assert_eq!(averaged(&fine, 2, 2), [191, 0]);
    let file = bitmap_file(3, &coverage);
    assert_eq!(file.len(), 54 + 2 * 12);
    assert_eq!(&file[54..57], [4, 4, 4], "the bottom row first");
    assert_eq!(file[18..26], [3, 0, 0, 0, 2, 0, 0, 0]);
}

#[test]
fn a_curve_undoes_a_change_of_levels() {
    // GDI's level 13 wherever the coverage is 32 (level 4), 31 at 255.
    let coverage = [0, 32, 32, 255, 0];
    let gdi = [0, 13, 13, 31, 2];
    let mut joint = Joint::new();
    joint.count(&coverage, &gdi);
    let own = joint.difference(&Curve::own());
    assert_eq!((own.lit, own.differing, own.steps), (4, 3, 9 + 9 + 2));
    let curve = joint.curve();
    assert_eq!((curve.0[32], curve.0[255], curve.0[0]), (13, 31, 0));
    // Coverage 100 is not in the strings: its own level.
    assert_eq!(curve.0[100], 12);
    let left = joint.difference(&curve);
    assert_eq!((left.lit, left.differing, left.steps), (4, 1, 2));
    // A pixel DirectWrite covers counts even where both levels are 0.
    let mut faint = Difference::default();
    faint.add(0, 5, 0, 2);
    faint.add(0, 0, 0, 7);
    assert_eq!((faint.lit, faint.differing), (2, 0));
    assert_eq!((widen(0), widen(13), widen(31)), (0, 107, 255));
}

#[cfg(windows)]
mod measure {
    use neuron_client::platform::dwrite::{DWriteBackend, Placement, Raster, Rendering};
    use neuron_client::text::font::{FontBackend, LogFont};

    use super::{
        Curve, Difference, Drawn, Joint, averaged, bitmap_file, drawn, field, moved, widen,
    };

    /// Every rasterisation tried, the client's first.
    fn rasters() -> Vec<Raster> {
        let mut out = vec![Raster::CLIENT];
        for rendering in [
            Rendering::GdiClassic,
            Rendering::GdiNatural,
            Rendering::Natural,
            Rendering::NaturalSymmetric,
        ] {
            for grayscale in [true, false] {
                for grid_fit in [true, false] {
                    for subpixels in [true, false] {
                        let raster = Raster {
                            rendering,
                            grayscale,
                            grid_fit,
                            subpixels,
                        };
                        if raster != Raster::CLIENT {
                            out.push(raster);
                        }
                    }
                }
            }
        }
        out
    }

    fn name(raster: Raster) -> String {
        format!(
            "{:?}, {}, grid fit {}, {}",
            raster.rendering,
            if raster.grayscale {
                "grayscale"
            } else {
                "ClearType"
            },
            if raster.grid_fit { "on" } else { "off" },
            if raster.subpixels {
                "mean of three"
            } else {
                "one byte"
            }
        )
    }

    /// DirectWrite's coverage of a string over GDI's bitmap, or why there is
    /// none to compare.
    fn cover(dw: &mut DWriteBackend, raster: Raster, d: &Drawn) -> Result<Vec<u8>, String> {
        cover_placed(dw, raster, Placement::default(), d)
    }

    /// [`cover`] at a placement; a larger scale is averaged down again.
    fn cover_placed(
        dw: &mut DWriteBackend,
        raster: Raster,
        place: Placement,
        d: &Drawn,
    ) -> Result<Vec<u8>, String> {
        let lf = LogFont::new(
            d.face.as_bytes(),
            d.height,
            d.weight >= 700,
            d.italic,
            false,
        );
        let face = dw.create_font(&lf).ok_or("DirectWrite made no face")?;
        let text: Vec<u16> = d.text.encode_utf16().collect();
        let family = dw.family(face).unwrap_or_default().to_owned();
        let extent = dw.text_extent(face, &text);
        let coverage = dw.draw_text_placed(raster, place, face, d.width, d.rows, &text);
        dw.delete_font(face);
        if !family.eq_ignore_ascii_case(&d.text_face) {
            return Err(format!("GDI drew {}, DirectWrite {family}", d.text_face));
        }
        // Another extent puts the letters elsewhere; their levels would be
        // compared with the wrong pixels.
        if extent != Some(d.extent) {
            return Err(format!("GDI's extent {:?}, ours {extent:?}", d.extent));
        }
        let coverage = coverage.ok_or_else(|| "DirectWrite drew nothing".to_owned())?;
        Ok(match place.scale {
            1 => coverage,
            scale => averaged(&coverage, d.width as usize, scale as usize),
        })
    }

    /// The strings' levels beside a rasterisation's coverage, `None` when
    /// one of them is not drawn.
    fn joint(
        dw: &mut DWriteBackend,
        raster: Raster,
        place: Placement,
        by: (isize, isize),
        strings: &[&Drawn],
    ) -> Option<Joint> {
        let mut out = Joint::new();
        for d in strings {
            let coverage = cover_placed(dw, raster, place, d).ok()?;
            let coverage = moved(&coverage, d.width as usize, by.0, by.1);
            out.count(&coverage, &d.channels[0]);
        }
        Some(out)
    }

    /// `joint` with its own levels and with a table of its own.
    fn both_ways(joint: &Joint) -> (Difference, Difference) {
        let own = joint.difference(&Curve::own());
        (own, joint.difference(&joint.curve()))
    }

    /// Whether the letters lie elsewhere: every string moved by whole pixels
    /// and drawn at parts of a pixel, then each string's and each letter's
    /// own best move.
    fn shifts(dw: &mut DWriteBackend, raster: Raster, white: &[&Drawn]) {
        println!(
            "\nMoved by whole pixels ({}): own levels; with a table",
            name(raster)
        );
        for dy in -1..=1 {
            for dx in -1..=1 {
                if let Some(j) = joint(dw, raster, Placement::default(), (dx, dy), white) {
                    let (own, with) = both_ways(&j);
                    println!("  x {dx:+} y {dy:+}: {own}; {with}");
                }
            }
        }
        println!("Drawn at parts of a pixel: own levels; with a table");
        for (dx, dy) in [-0.5f32, -0.25, 0.0, 0.25, 0.5]
            .into_iter()
            .flat_map(|dy| [-0.5f32, -0.25, 0.0, 0.25, 0.5].map(|dx| (dx, dy)))
        {
            let place = Placement { dx, dy, scale: 1 };
            if let Some(j) = joint(dw, raster, place, (0, 0), white) {
                let (own, with) = both_ways(&j);
                println!("  x {dx:+.2} y {dy:+.2}: {own}; {with}");
            }
        }
        println!("Each string's best whole move, and how many letters like which move best:");
        for d in white {
            let Ok(coverage) = cover(dw, raster, d) else {
                continue;
            };
            let width = d.width as usize;
            // The steps a move leaves in the columns `from..to`.
            let steps = |coverage: &[u8], from: usize, to: usize| -> u64 {
                let pixels = coverage.iter().zip(&d.channels[0]).enumerate();
                pixels
                    .filter(|(at, _)| (from..to).contains(&(at % width)))
                    .map(|(_, (&c, &g))| u64::from((c >> 3).abs_diff(g)))
                    .sum()
            };
            let moves: Vec<((isize, isize), Vec<u8>)> = (-1..=1)
                .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
                .map(|(dx, dy)| ((dx, dy), moved(&coverage, width, dx, dy)))
                .collect();
            // No move first, so that it wins a draw.
            let best = |from: usize, to: usize| {
                let still = moves.iter().filter(|m| m.0 == (0, 0));
                let others = moves.iter().filter(|m| m.0 != (0, 0));
                still
                    .chain(others)
                    .min_by_key(|m| steps(&m.1, from, to))
                    .map_or((0, 0), |m| m.0)
            };
            let mut letters = std::collections::BTreeMap::new();
            let mut pen = 0;
            for advance in advances(dw, d) {
                let to = (pen + advance).min(width);
                if steps(&vec![0; coverage.len()], pen, to) != 0 {
                    *letters.entry(best(pen, to)).or_insert(0) += 1;
                }
                pen = to;
            }
            println!("  {}: {:?}; {letters:?}", heading(d), best(0, width));
        }
    }

    /// The whole-pixel advances the port places the letters by.
    fn advances(dw: &mut DWriteBackend, d: &Drawn) -> Vec<usize> {
        let bold = d.weight >= 700;
        let lf = LogFont::new(d.face.as_bytes(), d.height, bold, d.italic, false);
        let Some(face) = dw.create_font(&lf) else {
            return Vec::new();
        };
        let widths = d.text.encode_utf16().map(|ch| {
            let width = dw.char_width(face, ch).unwrap_or(0);
            usize::try_from(width).unwrap_or(0)
        });
        let widths = widths.collect();
        dw.delete_font(face);
        widths
    }

    /// The strings sampled finer through a transform, as GDI samples its
    /// gray glyphs four by four: the closest is returned.
    fn sampled(dw: &mut DWriteBackend, white: &[&Drawn]) -> Option<(Raster, Placement, Curve)> {
        println!("\nSampled finer through a transform: own levels; with a table");
        let mut best: Option<(u64, (Raster, Placement, Curve))> = None;
        for scale in [4, 8] {
            for rendering in [
                Rendering::Aliased,
                Rendering::GdiClassic,
                Rendering::Natural,
            ] {
                for grid_fit in [true, false] {
                    let raster = Raster {
                        rendering,
                        grid_fit,
                        ..Raster::CLIENT
                    };
                    let place = Placement {
                        scale,
                        ..Placement::default()
                    };
                    let Some(j) = joint(dw, raster, place, (0, 0), white) else {
                        println!("  {scale} x {scale}, {}: not drawn", name(raster));
                        continue;
                    };
                    let (own, with) = both_ways(&j);
                    println!("  {scale} x {scale}, {}: {own}; {with}", name(raster));
                    if best.as_ref().is_none_or(|b| with.steps < b.0) {
                        best = Some((with.steps, (raster, place, j.curve())));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// The font's `gasp` table beside whether GDI smoothed the string.
    fn gasps(dw: &mut DWriteBackend, records: &[Drawn]) {
        println!(
            "\nThe font's gasp ranges (last em size: 1 grid fitting, 2 gray), the em size, and GDI:"
        );
        for d in records.iter().filter(|d| d.colour == [255; 3]) {
            let bold = d.weight >= 700;
            let lf = LogFont::new(d.face.as_bytes(), d.height, bold, d.italic, false);
            let Some(face) = dw.create_font(&lf) else {
                continue;
            };
            let (gasp, ppem) = (dw.gasp(face), dw.ppem(face));
            dw.delete_font(face);
            let drew = if d.aliased() {
                "not smoothed"
            } else {
                "smoothed"
            };
            println!("  {}: {gasp:?}, em {ppem:?}, {drew}", heading(d));
        }
    }

    /// For the owner's eye: the longest string at 19, 28 and 38 pixels, each
    /// as GDI drew it, as the client draws it now, and as it would with each
    /// of `others` (a string GDI did not smooth: without smoothing), one
    /// below the other; at its size and four times as large, two pictures
    /// beside the record file.
    fn pictures(
        dw: &mut DWriteBackend,
        path: &str,
        strings: &[Drawn],
        others: &[(Raster, Placement, Curve)],
    ) {
        let place = Placement::default();
        let own = (Raster::CLIENT, place, Curve::own());
        let unsmoothed = Raster {
            rendering: Rendering::Aliased,
            ..Raster::CLIENT
        };
        let unsmoothed = [(unsmoothed, place, Curve::own())];
        let mut lines: Vec<(usize, Vec<u8>)> = Vec::new();
        println!("\nThe pictures' lines, from the top:");
        for height in [19, 28, 38] {
            let plain = |d: &&Drawn| d.colour == [255; 3] && d.weight == 400 && d.height == height;
            let Some(d) = strings.iter().filter(plain).max_by_key(|d| d.width) else {
                continue;
            };
            let width = d.width as usize;
            let gdi = d.channels[0].iter().map(|&level| widen(level)).collect();
            lines.push((width, gdi));
            println!("  {}: GDI", heading(d));
            let others = if d.aliased() { &unsmoothed } else { others };
            for (raster, place, curve) in std::iter::once(&own).chain(others) {
                if let Ok(coverage) = cover_placed(dw, *raster, *place, d) {
                    let levels = coverage.iter().map(|&c| widen(curve.0[usize::from(c)]));
                    lines.push((width, levels.collect()));
                    println!("    {}, scale {}", name(*raster), place.scale);
                }
            }
            // A gray rule between the strings.
            lines.push((1, vec![96; 2]));
        }
        let width = lines.iter().map(|l| l.0).max().unwrap_or(1);
        for times in [1, 4] {
            let mut pixels = Vec::new();
            for (wide, line) in &lines {
                for row in line.chunks_exact(*wide) {
                    let fill = if *wide == 1 { row[0] } else { 0 };
                    let mut out: Vec<u8> = row
                        .iter()
                        .flat_map(|&v| std::iter::repeat_n(v, times))
                        .collect();
                    out.resize(width * times, fill);
                    for _ in 0..times {
                        pixels.extend_from_slice(&out);
                    }
                }
            }
            let file =
                std::path::Path::new(path).with_file_name(format!("gdi_glyphs_{times}x.bmp"));
            std::fs::write(&file, bitmap_file(width * times, &pixels)).expect("the picture");
            println!("  {}", file.display());
        }
    }

    /// The five-bit channels the port's rich text gives a coverage in a
    /// colour over black (`RichSurface::blend`, `to_a1r5g5b5`).
    fn blended(coverage: u8, colour: u8) -> u8 {
        (((u32::from(colour) * u32::from(coverage) + 127) / 255) >> 3) as u8
    }

    fn heading(d: &Drawn) -> String {
        let [r, g, b] = d.colour;
        format!(
            "{} {} w{} {r:02x}{g:02x}{b:02x} {:?}",
            d.face, d.height, d.weight, d.text
        )
    }

    #[test]
    fn gdi_glyphs_beside_directwrites() {
        let Ok(path) = std::env::var("OUTPOST_GDI_GLYPHS") else {
            println!("OUTPOST_GDI_GLYPHS is not set; nothing to measure");
            return;
        };
        let text = std::fs::read_to_string(&path).expect("OUTPOST_GDI_GLYPHS");
        let mut lines = text.lines();
        let settings = lines.next().expect("the settings line");
        println!("GDI's smoothing settings: {settings}");
        assert!(field(settings, "smoothing").is_some(), "no settings line");
        let records: Vec<Drawn> = lines
            .map(|line| drawn(line).unwrap_or_else(|| panic!("a malformed record: {line}")))
            .collect();
        assert!(!records.is_empty(), "no strings in {path}");
        let mut dw = DWriteBackend::new().expect("DirectWrite");

        println!("\nGDI's red levels before the cut to five bits, value:count");
        for d in &records {
            println!("  {}: {}", heading(d), d.levels8);
        }
        gasps(&mut dw, &records);
        println!("\nStrings left out:");
        let mut compared = Vec::new();
        for d in records {
            match cover(&mut dw, Raster::CLIENT, &d) {
                Ok(_) => compared.push(d),
                Err(why) => println!("  {}: {why}", heading(&d)),
            }
        }
        assert!(!compared.is_empty(), "no string to compare");
        let (aliased, smooth): (Vec<_>, Vec<_>) = compared.iter().partition(|d| d.aliased());
        println!("\nStrings GDI drew without antialiasing: now | aliased:");
        for d in &aliased {
            let cells = [Rendering::GdiClassic, Rendering::Aliased].map(|rendering| {
                let raster = Raster {
                    rendering,
                    ..Raster::CLIENT
                };
                let own = Curve::own();
                let mut difference = Difference::default();
                let Ok(coverage) = cover(&mut dw, raster, d) else {
                    return "not drawn".to_owned();
                };
                for (channel, &colour) in d.channels.iter().zip(&d.colour) {
                    let full = blended(255, colour);
                    for (&c, &g) in coverage.iter().zip(channel) {
                        let g = if g == full { 31 } else { g };
                        difference.add(g, c, own.0[usize::from(c)], 1);
                    }
                }
                difference.to_string()
            });
            println!("  {}: {}", heading(d), cells.join(" | "));
        }
        let (white, coloured): (Vec<&Drawn>, Vec<&Drawn>) =
            smooth.into_iter().partition(|d| d.colour == [255; 3]);

        println!("\nWhite strings, each rasterisation with its own levels, then with a table:");
        let mut results = Vec::new();
        for raster in rasters() {
            let mut joint = Joint::new();
            let mut missing = 0;
            for d in &white {
                match cover(&mut dw, raster, d) {
                    Ok(coverage) => joint.count(&coverage, &d.channels[0]),
                    Err(_) => missing += 1,
                }
            }
            let curve = joint.curve();
            let (own, with) = (joint.difference(&Curve::own()), joint.difference(&curve));
            println!("  {}: {own}; {with}", name(raster));
            if missing != 0 {
                println!("    {missing} strings not drawn");
                continue;
            }
            results.push((raster, joint, curve, own, with));
        }
        let Some(client) = results.iter().find(|r| r.0 == Raster::CLIENT) else {
            println!("the client's rasterisation drew nothing to compare");
            return;
        };
        let mode = results.iter().min_by_key(|r| r.3.steps).unwrap_or(client);
        let both = results.iter().min_by_key(|r| r.4.steps).unwrap_or(client);
        println!("\nSummary over {} white strings:", white.len());
        println!("  now:   {}", client.3);
        println!("  mode:  {} ({})", mode.3, name(mode.0));
        println!("  curve: {}", client.4);
        println!("  both:  {} ({})", both.4, name(both.0));

        shifts(&mut dw, client.0, &white);
        shifts(&mut dw, both.0, &white);
        let fine = sampled(&mut dw, &white);
        let mut others = vec![(both.0, Placement::default(), both.2.clone())];
        others.extend(fine);
        pictures(&mut dw, &path, &compared, &others);

        for (title, (raster, joint, curve, ..)) in [("now", client), ("both", both)] {
            println!(
                "\nGDI's level per coverage of {title:?} ({}): coverage -> table, GDI level:count",
                name(*raster)
            );
            for (coverage, row) in joint.0.iter().enumerate() {
                if row.iter().all(|&n| n == 0) {
                    continue;
                }
                let counts: Vec<String> = row
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| **n != 0)
                    .map(|(level, n)| format!("{level}:{n}"))
                    .collect();
                println!(
                    "  {coverage:3} (level {:2}) -> {:2}   {}",
                    coverage >> 3,
                    curve.0[coverage],
                    counts.join(" ")
                );
            }
        }

        println!("\nPer white string: now | mode | curve | both, the tables fitted over all:");
        for d in &white {
            let mut cells = Vec::new();
            for (raster, curve) in [
                (client.0, &Curve::own()),
                (mode.0, &Curve::own()),
                (client.0, &client.2),
                (both.0, &both.2),
            ] {
                let mut difference = Difference::default();
                if let Ok(coverage) = cover(&mut dw, raster, d) {
                    for (&c, &g) in coverage.iter().zip(&d.channels[0]) {
                        difference.add(g, c, curve.0[usize::from(c)], 1);
                    }
                }
                cells.push(difference.to_string());
            }
            println!("  {}: {}", heading(d), cells.join(" | "));
        }

        // Rich text: GDI blends the colour itself. The same tables, made
        // from white, tell whether its levels depend on the colour.
        println!("\nCOLOURED strings, all three channels: now | curve | both, white's tables:");
        let mut totals = [Difference::default(); 3];
        for d in &coloured {
            let mut cells = Vec::new();
            for (total, (raster, curve)) in totals.iter_mut().zip([
                (client.0, None),
                (client.0, Some(&client.2)),
                (both.0, Some(&both.2)),
            ]) {
                let mut difference = Difference::default();
                if let Ok(coverage) = cover(&mut dw, raster, d) {
                    for (channel, &colour) in d.channels.iter().zip(&d.colour) {
                        for (&c, &g) in coverage.iter().zip(channel) {
                            let drawn = curve.map_or(c, |t| widen(t.0[usize::from(c)]));
                            difference.add(g, c, blended(drawn, colour), 1);
                        }
                    }
                }
                total.plus(difference);
                cells.push(difference.to_string());
            }
            println!("  {}: {}", heading(d), cells.join(" | "));
        }
        let totals: Vec<String> = totals.iter().map(ToString::to_string).collect();
        println!("  all: {}", totals.join(" | "));
    }
}
