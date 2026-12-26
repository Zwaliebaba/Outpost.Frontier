//! D290: GDI's antialiased glyphs beside DirectWrite's, pixel by pixel.
//!
//! `Oracle.exe gdi-fonts` (`CppSource/Oracle/oracle_gdi_fonts.cpp`) draws the
//! strings of `tests/fixtures/oracle/gdi_glyphs.list` with GDI, as the
//! reference's font atlas does, and writes the five-bit pixels to
//! `gdi_glyphs.jsonl`. The measurement here draws the same strings with
//! every rasterisation of DirectWrite's and prints how many pixels differ:
//! with the client's rasterisation and with the closest one, each with its
//! own levels and with the table of levels that fits GDI's best. Those are
//! printed only: the owner accepted what is left of them (PT114,
//! 2026-12-26). Strings GDI drew without antialiasing (a font's `gasp`
//! table asks for that at some sizes) are judged: the client smooths
//! exactly the strings GDI does, and draws the others pixel for pixel alike.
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
    use neuron_client::platform::dwrite::{DWriteBackend, Raster, Rendering};
    use neuron_client::text::font::{FontBackend, LogFont};

    use super::{Curve, Difference, Drawn, Joint, drawn, field, widen};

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

    fn log_font(d: &Drawn) -> LogFont {
        let bold = d.weight >= 700;
        LogFont::new(d.face.as_bytes(), d.height, bold, d.italic, false)
    }

    /// DirectWrite's coverage of a string over GDI's bitmap, or why there is
    /// none to compare.
    fn cover(dw: &mut DWriteBackend, raster: Raster, d: &Drawn) -> Result<Vec<u8>, String> {
        let face = dw
            .create_font(&log_font(d))
            .ok_or("DirectWrite made no face")?;
        let text: Vec<u16> = d.text.encode_utf16().collect();
        let family = dw.family(face).unwrap_or_default().to_owned();
        let extent = dw.text_extent(face, &text);
        let coverage = dw.draw_text_as(raster, face, 0, 0, d.width, d.rows, &text);
        dw.delete_font(face);
        if !family.eq_ignore_ascii_case(&d.text_face) {
            return Err(format!("GDI drew {}, DirectWrite {family}", d.text_face));
        }
        // Another extent puts the letters elsewhere; their levels would be
        // compared with the wrong pixels.
        if extent != Some(d.extent) {
            return Err(format!("GDI's extent {:?}, ours {extent:?}", d.extent));
        }
        coverage.ok_or_else(|| "DirectWrite drew nothing".to_owned())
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
        println!("\nThe em size, and whether the client and GDI smooth:");
        let mut other_way = Vec::new();
        for d in &records {
            let lf = log_font(d);
            let face = dw.create_font(&lf).expect("a face");
            let (em, raster) = (dw.ppem(face), dw.raster(face));
            dw.delete_font(face);
            let smooth = raster == Some(Raster::CLIENT);
            println!("  {}: em {em:?}, {smooth}, {}", heading(d), !d.aliased());
            if smooth == d.aliased() {
                other_way.push(heading(d));
            }
        }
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
        println!("\nStrings GDI drew without antialiasing: smoothed | as the client draws them:");
        let mut unlike = Vec::new();
        for d in &aliased {
            let cells = [Raster::CLIENT, Raster::SHARP].map(|raster| {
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
                if raster == Raster::SHARP && difference.differing != 0 {
                    unlike.push(heading(d));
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

        // Judged last, so that a failure leaves the whole measurement in the log.
        assert!(other_way.is_empty(), "smoothed unlike GDI's: {other_way:?}");
        assert!(!aliased.is_empty(), "GDI smoothed every string");
        assert!(unlike.is_empty(), "not drawn as GDI draws them: {unlike:?}");
    }
}
