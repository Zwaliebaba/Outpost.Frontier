//! Gate G5.4, the visual check (decision O62): the screenshots of a fixed
//! set of scenes (`tests/fixtures/screenshot_set.txt`: the main menu, a base
//! room, space, combat, a nebula and the jump tunnel) taken by the port's
//! client in its port runs, against the C++ client's of the same script,
//! by record 0004's Tier C metric (`neuron_client::render::compare`,
//! `STARTING`: t = 8, p = 0.5 %, m = 1.5; decision O53 (4)).
//!
//! - `the_screenshot_set_matches_the_cpp_clients`: every scene judged
//!   passes; a scene that names an open temporary divergence row is
//!   compared and reported only; a pending scene is listed. For the owner's
//!   review (Tier C) the test writes, into `screenshot-set/` of the output
//!   folder, each compared scene's image (the C++ shot, the port's and the
//!   difference side by side, as PNG) and `report.md` with the numbers.
//!
//!   The inventory's hold bar is judged by itself, whatever its scene's
//!   verdict.
//!
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the oracle job's output folder;
//! without it the test prints a notice and returns. A port run that the
//! job did not run on this branch (`OUTPOST_PORT_RUNS`) is not compared.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use neuron_client::render::compare::{STARTING, compare};
use neuron_core::image::{RgbImage, bmp, write};

/// One scene of the set.
#[derive(Debug)]
struct Scene {
    name: String,
    /// `None` for a pending scene.
    runs: Option<(String, String, String)>,
    verdict: Verdict,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Judged,
    /// Reported only while the named temporary row is open.
    Reported(String),
    /// Reported only until its first run is read; it names no divergence.
    New,
    Pending,
}

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn parse_scenes(text: &str) -> Vec<Scene> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            assert_eq!(f.len(), 5, "screenshot_set.txt: five fields in {l:?}");
            let verdict = match f[4] {
                "judged" => Verdict::Judged,
                "new" => Verdict::New,
                "pending" => Verdict::Pending,
                row if row.starts_with('D') => Verdict::Reported(row.to_string()),
                other => panic!("screenshot_set.txt: unknown verdict {other:?}"),
            };
            let runs = if verdict == Verdict::Pending {
                assert!(
                    f[1..4].iter().all(|&x| x == "-"),
                    "screenshot_set.txt: a pending scene has no runs ({l:?})"
                );
                None
            } else {
                Some((f[1].to_string(), f[2].to_string(), f[3].to_string()))
            };
            Scene {
                name: f[0].to_string(),
                runs,
                verdict,
            }
        })
        .collect()
}

/// Whether `row` is an open temporary row of `design/divergences.md`.
fn open_temporary_row(row: &str) -> bool {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/divergences.md");
    let text = fs::read_to_string(path).expect("design/divergences.md");
    let start = format!("| {row} |");
    text.lines()
        .find(|l| l.starts_with(&start))
        .is_some_and(|l| l.contains("| Temporary"))
}

/// Whether the job ran the port run `name` (`OUTPOST_PORT_RUNS`; unset or
/// empty means every run).
fn selected(name: &str) -> bool {
    let only = std::env::var("OUTPOST_PORT_RUNS").unwrap_or_default();
    only.split_whitespace().next().is_none() || only.split_whitespace().any(|n| n == name)
}

/// The run's screenshot of the dump `label` (`shot_NNNN_<label>.bmp`).
fn shot(dir: &Path, label: &str) -> Option<PathBuf> {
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

fn load(path: &Path) -> Result<RgbImage, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    bmp::decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The main menu's regions measured apart (D2033, the conductor's request
/// of 2026-12-04): the strip at x 57 to 79 inside each of the five
/// buttons, where the port drew a band brighter than the C++'s, and a
/// control strip at x 90 to 112 over the same rows. Inclusive pixel
/// bounds: (name, x0, x1, y0, y1).
const MAIN_MENU_REGIONS: [(&str, u32, u32, u32, u32); 10] = [
    ("band 1", 57, 79, 207, 251),
    ("band 2", 57, 79, 288, 332),
    ("band 3", 57, 79, 369, 414),
    ("band 4", 57, 79, 451, 495),
    ("band 5", 57, 79, 532, 577),
    ("control 1", 90, 112, 207, 251),
    ("control 2", 90, 112, 288, 332),
    ("control 3", 90, 112, 369, 414),
    ("control 4", 90, 112, 451, 495),
    ("control 5", 90, 112, 532, 577),
];

/// One region's comparison: its pixel count, the pixels whose largest
/// channel difference is above the metric's `t` (record 0004's 8), and the
/// mean signed difference per channel (port − C++; red, green, blue).
#[derive(Debug, PartialEq)]
struct RegionDiff {
    pixels: u32,
    off: u32,
    mean_signed: [f64; 3],
}

fn region_diff(cpp: &RgbImage, port: &RgbImage, x: (u32, u32), y: (u32, u32), t: u8) -> RegionDiff {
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

/// The main menu's region lines for the report and the log.
fn main_menu_regions(cpp: &RgbImage, port: &RgbImage) -> Vec<String> {
    MAIN_MENU_REGIONS
        .iter()
        .map(|&(name, x0, x1, y0, y1)| {
            let d = region_diff(cpp, port, (x0, x1), (y0, y1), 8);
            format!(
                "main-menu {name} (x {x0}-{x1}, y {y0}-{y1}): {} of {} pixels off, mean port - C++ R {:+.2} G {:+.2} B {:+.2}",
                d.off, d.pixels, d.mean_signed[0], d.mean_signed[1], d.mean_signed[2]
            )
        })
        .collect()
}

/// The tiles a near-miss scene's report lists: square tiles of this side,
/// the worst first, at most this many.
const TILE: u32 = 64;
const TILES_LISTED: usize = 10;
/// A failing scene below this share of mismatched pixels lists its tiles.
const TILES_BELOW_SHARE: f64 = 5.0;

/// The worst tiles of a scene that misses the metric narrowly: each
/// `TILE`-square tile's off pixels (above record 0004's `t`) and mean
/// signed difference, the `TILES_LISTED` with the most off pixels, so the
/// report shows where the difference lies (G5.4's causes).
fn worst_tiles(name: &str, cpp: &RgbImage, port: &RgbImage) -> Vec<String> {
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

/// The scenes with the inventory's hold bar and where it is on their 1024
/// by 768 pictures (x and y, inclusive), judged by itself (PT148): the
/// scenes are reported only, for their texts (D1731).
const HOLD_BAR_SCENES: [&str; 3] = ["inventory-1", "inventory-2", "inventory-3"];
const HOLD_BAR: [(u32, u32); 2] = [(200, 305), (480, 495)];

/// The bar's pixels in the colour of a used cell (`cargofull.3db`), of a
/// free one (`cargoempty.3db`) and of a selected one (`cargoselected.3db`).
fn hold_bar(image: &RgbImage) -> [u32; 3] {
    const COLOURS: [[u8; 3]; 3] = [[127, 189, 210], [139, 140, 144], [240, 226, 84]];
    let [x, y] = HOLD_BAR;
    let mut pixels = [0; 3];
    for py in y.0..=y.1.min(image.height.saturating_sub(1)) {
        for px in x.0..=x.1.min(image.width.saturating_sub(1)) {
            let at = image.pixel(px, py);
            for (n, colour) in pixels.iter_mut().zip(COLOURS) {
                *n += u32::from(at.iter().zip(colour).all(|(a, c)| a.abs_diff(c) <= 16));
            }
        }
    }
    pixels
}

/// Why the port's hold bar is not the C++ client's: a cell's colour covers
/// more or less of it by more than a column of the bar's 16 rows, or the
/// C++ picture shows no bar partly full there.
fn hold_bar_fault(cpp: [u32; 3], port: [u32; 3]) -> Option<String> {
    let [used, free, selected] = cpp;
    if used + selected < 100 || free < 100 {
        return Some(format!("the C++ client's bar was not found: {cpp:?}"));
    }
    let far = cpp.iter().zip(port).any(|(c, p)| c.abs_diff(p) > 16);
    far.then(|| format!("used, free and selected pixels {port:?}, the C++ client's {cpp:?}"))
}

/// The C++ shot, the port's and the difference side by side, as BGRA.
fn side_by_side(images: [&RgbImage; 3]) -> (u32, u32, Vec<u8>) {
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

#[test]
fn the_screenshot_set_matches_the_cpp_clients() {
    let scenes = parse_scenes(&fixture("screenshot_set.txt"));
    assert!(!scenes.is_empty(), "screenshot_set.txt names no scene");
    for s in &scenes {
        if let Verdict::Reported(row) = &s.verdict {
            assert!(
                open_temporary_row(row),
                "{}: {row} is not an open temporary divergence row",
                s.name
            );
        }
    }
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: the screenshot set is not compared");
        return;
    };
    let out = root.join("screenshot-set");
    fs::create_dir_all(&out).expect("the report folder");

    // The settings both clients ran with: the owner machine's set
    // (design/scripts/g54-screenshot-set.ps1) leaves the C++ client's seeded
    // options in `PerfOptions-default.ini`; CI's runs have none.
    let settings = match fs::read_to_string(root.join("PerfOptions-default.ini")) {
        Ok(text) => {
            let options: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| l.contains(" = "))
                .collect();
            format!(
                "Both clients ran with the options the C++ client seeded on this machine \
                 (`PerfOptions-default.ini`): {}.",
                options.join(", ")
            )
        }
        Err(_) => "Both clients ran with the oracle job's `PerfOptions.ini` (the version and \
                   the machine-warning skip only): every detail option at 0 on the \
                   GPU-less runner."
            .to_string(),
    };
    let mut report = format!(
        "## Gate G5.4: the screenshot set\n\n\
         Record 0004's Tier C metric: t = 8, p = 0.5 %, m = 1.5. {settings} Each \
         scene's image in `screenshot-set/` shows the C++ shot, the port's and the \
         difference (grey: the error times 8; red: a pixel that does not match).\n\n\
         | Scene | Runs | Verdict | Pixels not matching | Mean error | Largest error | Result |\n\
         | --- | --- | --- | --- | --- | --- | --- |\n"
    );
    let mut failed = Vec::new();
    for s in &scenes {
        let verdict = match &s.verdict {
            Verdict::Judged => "judged".to_string(),
            Verdict::Reported(row) => format!("reported ({row})"),
            Verdict::New => "reported (new)".to_string(),
            Verdict::Pending => "pending".to_string(),
        };
        let Some((port, cpp, label)) = &s.runs else {
            let _ = writeln!(report, "| {} | - | {verdict} | | | | no shot yet |", s.name);
            println!("{}: pending, no shot yet", s.name);
            continue;
        };
        let runs = format!("{port} / {cpp}, `{label}`");
        if !selected(port) {
            let _ = writeln!(
                report,
                "| {} | {runs} | {verdict} | | | | not run on this branch |",
                s.name
            );
            println!(
                "{}: {port} not run on this branch (OUTPOST_PORT_RUNS); not compared",
                s.name
            );
            continue;
        }
        let pair = (shot(&root.join(cpp), label), shot(&root.join(port), label));
        let result = match pair {
            (None, _) => Err(format!("the C++ run {cpp} has no shot labelled {label}")),
            (_, None) => Err(format!("the port run {port} has no shot labelled {label}")),
            (Some(c), Some(p)) => load(&c).and_then(|c| {
                let p = load(&p)?;
                compare(&c, &p, STARTING)
                    .map(|r| (c, p, r))
                    .map_err(|e| e.to_string())
            }),
        };
        match result {
            Err(why) => {
                let _ = writeln!(report, "| {} | {runs} | {verdict} | | | | {why} |", s.name);
                println!("{}: {why}", s.name);
                if s.verdict == Verdict::Judged {
                    failed.push(format!("{}: {why}", s.name));
                }
            }
            Ok((c, p, r)) => {
                let share = r.mismatched as f64 * 100.0 / r.pixels as f64;
                let outcome = if r.passed { "passes" } else { "fails" };
                let _ = writeln!(
                    report,
                    "| {} | {runs} | {verdict} | {} of {} ({share:.3} %) | {:.3} | {} | {outcome} |",
                    s.name, r.mismatched, r.pixels, r.mean_error, r.max_error
                );
                println!(
                    "{}: {} of {} pixels do not match ({share:.3} %), mean error {:.3}, largest {}; {outcome} ({verdict})",
                    s.name, r.mismatched, r.pixels, r.mean_error, r.max_error
                );
                let (w, h, bgra) = side_by_side([&c, &p, &r.difference]);
                match write::png(w, h, &bgra) {
                    Ok(png) => {
                        let _ = fs::write(out.join(format!("{}.png", s.name)), png);
                    }
                    Err(e) => println!("{}: the image was not written ({e:?})", s.name),
                }
                if s.name == "main-menu" {
                    let lines = main_menu_regions(&c, &p);
                    report.push_str("\nmain-menu's regions:\n\n");
                    for line in &lines {
                        println!("{line}");
                        let _ = writeln!(report, "- {line}");
                    }
                    report.push('\n');
                }
                if HOLD_BAR_SCENES.contains(&s.name.as_str()) {
                    let (ours, theirs) = (hold_bar(&p), hold_bar(&c));
                    let line = format!(
                        "{} hold bar: used, free and selected pixels {ours:?}, C++ {theirs:?}",
                        s.name
                    );
                    println!("{line}");
                    let _ = writeln!(report, "\n- {line}\n");
                    if let Some(why) = hold_bar_fault(theirs, ours) {
                        failed.push(format!("{}: the hold's bar: {why}", s.name));
                    }
                }
                if !r.passed && share < TILES_BELOW_SHARE {
                    let lines = worst_tiles(&s.name, &c, &p);
                    let _ = writeln!(report, "\n{}'s worst tiles:\n", s.name);
                    for line in &lines {
                        println!("{line}");
                        let _ = writeln!(report, "- {line}");
                    }
                    report.push('\n');
                }
                if let (true, Verdict::Reported(row)) = (r.passed, &s.verdict) {
                    println!(
                        "{}: passes; set its verdict to judged and remove {row}",
                        s.name
                    );
                }
                if !r.passed && s.verdict == Verdict::Judged {
                    failed.push(format!(
                        "{}: {share:.3} % of the pixels do not match, mean error {:.3}",
                        s.name, r.mean_error
                    ));
                }
            }
        }
    }
    fs::write(out.join("report.md"), &report).expect("report.md");
    assert!(
        failed.is_empty(),
        "screenshots outside record 0004's metric: {failed:#?}"
    );
}

#[test]
fn the_set_names_each_scene_once() {
    let scenes = parse_scenes(&fixture("screenshot_set.txt"));
    let mut names: Vec<&str> = scenes.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    let count = names.len();
    names.dedup();
    assert_eq!(names.len(), count, "a scene is named twice");
    for want in [
        "main-menu",
        "base-room",
        "space",
        "combat",
        "jump-tunnel",
        "nebula",
    ] {
        assert!(
            names.contains(&want),
            "O62's scene {want} is not in the set"
        );
    }
}

/// The space scene each dump's screenshot shows, from both clients'
/// `layout.jsonl` (`scenedump` and its `spacecam`, `spaceobj` and `fxobj`
/// records: the escorts' draw, D1435, and the combat's explosion, D2036):
/// for the approach scenes and the combat scene, each side's particle
/// effects, the
/// camera of each side and every ship either side looked at, with its
/// distance, whether it was drawn and its LOD distance. A report for the
/// owner and the streams; nothing is judged, and a run without the
/// records prints that it has none.
#[test]
fn the_reported_scenes_space_records() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: no scene records are reported");
        return;
    };
    // A dump's records: the `scenedump` head with the label, then the
    // records it counts.
    let records = |dir: &Path, label: &str| -> Option<Vec<String>> {
        let text = fs::read_to_string(dir.join("layout.jsonl")).ok()?;
        let lines: Vec<&str> = text.lines().collect();
        let head = r#""rec":"scenedump","#;
        let named = format!(r#""label":"{label}","#);
        let at = lines
            .iter()
            .position(|l| l.contains(head) && l.contains(&named))?;
        let count: usize = lines[at]
            .split(r#""records":"#)
            .nth(1)?
            .trim_end_matches('}')
            .parse()
            .ok()?;
        Some(
            lines[at + 1..=at + count]
                .iter()
                .map(|l| (*l).to_owned())
                .collect(),
        )
    };
    let field = |line: &str, name: &str| -> String {
        let key = format!("\"{name}\":");
        line.split(&key)
            .nth(1)
            .map(|rest| {
                let end = if rest.starts_with('[') {
                    rest.find(']').map_or(rest.len(), |i| i + 1)
                } else {
                    rest.find([',', '}']).unwrap_or(rest.len())
                };
                rest[..end].to_owned()
            })
            .unwrap_or_default()
    };
    let scenes = parse_scenes(&fixture("screenshot_set.txt"));
    for s in &scenes {
        let Some((port_run, cpp_run, label)) = &s.runs else {
            continue;
        };
        if !label.starts_with("approach") && s.name != "combat" && !s.name.starts_with("explosion")
        {
            continue;
        }
        let (cpp, port) = (
            records(&root.join(cpp_run), label),
            records(&root.join(port_run), label),
        );
        println!("{} ({port_run} / {cpp_run}, {label}):", s.name);
        for (side, recs) in [("C++ ", &cpp), ("port", &port)] {
            let Some(recs) = recs else {
                println!("  {side}: no scene records");
                continue;
            };
            for l in recs.iter().filter(|l| l.contains(r#""rec":"spacecam""#)) {
                println!(
                    "  {side} camera pos {} orient {} fov {} near {} range {}",
                    field(l, "pos"),
                    field(l, "orient"),
                    field(l, "half_fov_x"),
                    field(l, "near"),
                    field(l, "range")
                );
            }
            // The particle effects the walk looked at (`fxobj`, D2036).
            let fx: Vec<&String> = recs
                .iter()
                .filter(|l| l.contains(r#""rec":"fxobj""#))
                .collect();
            if !fx.is_empty() {
                let shown = fx.iter().filter(|l| field(l, "visible") == "true").count();
                println!(
                    "  {side} particle effects: {} walked, {shown} visible",
                    fx.len()
                );
                for l in &fx {
                    println!(
                        "    {} type {} pos {} instance {} visible {} flags {} radius {} run {} pflags {} lod {}",
                        field(l, "vis"),
                        field(l, "type"),
                        field(l, "pos"),
                        field(l, "instance"),
                        field(l, "visible"),
                        field(l, "flags"),
                        field(l, "radius"),
                        field(l, "run_time"),
                        field(l, "pflags"),
                        field(l, "lod")
                    );
                }
            }
            // The explosion series (D1438) lists every object kind (the
            // bolts and the debris among them) with its orientation.
            let explosion = s.name.starts_with("explosion");
            let ships: Vec<&String> = recs
                .iter()
                .filter(|l| {
                    l.contains(r#""rec":"spaceobj""#) && (explosion || field(l, "kind") == "1")
                })
                .collect();
            let drawn = ships
                .iter()
                .filter(|l| field(l, "queued") == "true")
                .count();
            println!(
                "  {side} {}: {} looked at, {drawn} drawn",
                if explosion { "objects" } else { "ships" },
                ships.len()
            );
            for l in ships {
                // D1437: the C++ records the engine instance and the
                // appearance's instance value for it (an opacity's bits).
                let value = match (field(l, "inst"), field(l, "ival")) {
                    (inst, ival) if inst.is_empty() && ival.is_empty() => String::new(),
                    (inst, ival) if inst.is_empty() => {
                        let bits: u32 = ival.parse().unwrap_or(0);
                        format!(" value {bits:#010x} ({})", f32::from_bits(bits))
                    }
                    (inst, ival) if ival.is_empty() => format!(" inst {inst} no value"),
                    (inst, ival) => {
                        let bits: u32 = ival.parse().unwrap_or(0);
                        format!(" inst {inst} value {bits:#010x} ({})", f32::from_bits(bits))
                    }
                };
                let orient = if explosion {
                    format!(" kind {} orient {}", field(l, "kind"), field(l, "orient"))
                } else {
                    String::new()
                };
                println!(
                    "    id {} pos {} dist {} drawn {} lod {} render {}{}{value}{orient}",
                    field(l, "id"),
                    field(l, "pos"),
                    field(l, "dist"),
                    field(l, "queued"),
                    field(l, "lod"),
                    field(l, "render"),
                    if l.contains(r#""model":false"#) {
                        " (no model)"
                    } else {
                        ""
                    }
                );
            }
        }
    }
}

/// PT148: a bar the port leaves empty, or half as full, fails whatever the
/// scene's verdict; an equal one, and one a pixel's width off, does not.
#[test]
fn an_empty_hold_bar_is_not_the_cpp_clients() {
    let picture = |used: u32, colour: [u8; 3]| {
        let mut image = RgbImage {
            width: 1024,
            height: 768,
            rgb: vec![20; 1024 * 768 * 3],
        };
        for y in 480..=495u32 {
            for x in 200..=305u32 {
                let i = ((y * 1024 + x) * 3) as usize;
                let cell = if x < 200 + used {
                    colour
                } else {
                    [139, 140, 144]
                };
                image.rgb[i..i + 3].copy_from_slice(&cell);
            }
        }
        hold_bar(&image)
    };
    let (blue, yellow) = ([127, 189, 210], [240, 226, 84]);
    let cpp = picture(26, blue);
    assert_eq!(cpp, [26 * 16, 80 * 16, 0]);
    assert_eq!(hold_bar_fault(cpp, picture(26, blue)), None);
    assert_eq!(hold_bar_fault(cpp, picture(27, blue)), None);
    for other in [picture(0, blue), picture(13, blue), picture(26, yellow)] {
        assert!(hold_bar_fault(cpp, other).is_some(), "{other:?}");
    }
    let nothing = hold_bar(&RgbImage {
        width: 1024,
        height: 768,
        rgb: vec![20; 1024 * 768 * 3],
    });
    assert!(hold_bar_fault(nothing, nothing).is_some(), "no bar at all");
}

/// The region measure on two synthetic images: a strip of the port's 10
/// brighter in red and 2 darker in blue over 4 of the region's 6 pixels.
#[test]
fn a_regions_off_pixels_and_signed_means_are_measured() {
    let (w, h) = (4u32, 3u32);
    let cpp = RgbImage {
        width: w,
        height: h,
        rgb: vec![100; (w * h * 3) as usize],
    };
    let mut port = cpp.clone();
    for y in 0..2 {
        for x in 1..3 {
            let i = ((y * w + x) * 3) as usize;
            port.rgb[i] = 110;
            port.rgb[i + 2] = 98;
        }
    }
    let d = region_diff(&cpp, &port, (1, 3), (0, 1), 8);
    assert_eq!(d.pixels, 6);
    assert_eq!(d.off, 4, "10 is above t = 8");
    let expect = [40.0 / 6.0, 0.0, -8.0 / 6.0];
    for (got, want) in d.mean_signed.iter().zip(expect) {
        assert!((got - want).abs() < 1e-9, "{:?}", d.mean_signed);
    }
    // Bounds past the image are cut to it.
    assert_eq!(region_diff(&cpp, &port, (0, 99), (0, 99), 8).pixels, 12);
    assert_eq!(main_menu_regions(&cpp, &port).len(), 10);
}

/// A near-miss scene lists its worst tiles, most off pixels first, and
/// leaves out the tiles without any.
#[test]
fn the_worst_tiles_come_first() {
    let (w, h) = (TILE * 3, TILE);
    let cpp = RgbImage {
        width: w,
        height: h,
        rgb: vec![50; (w * h * 3) as usize],
    };
    let mut port = cpp.clone();
    // Tile 2 gets 3 off pixels, tile 0 one; tile 1 none.
    for x in [2 * TILE, 2 * TILE + 1, 2 * TILE + 2, 5] {
        port.rgb[(x * 3) as usize] = 90;
    }
    let lines = worst_tiles("s", &cpp, &port);
    assert_eq!(lines.len(), 2, "{lines:#?}");
    assert!(
        lines[0].starts_with(&format!(
            "s tile (x {}-{}, y 0-{}): 3 of {} pixels off",
            2 * TILE,
            3 * TILE - 1,
            TILE - 1,
            TILE * TILE
        )),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].starts_with("s tile (x 0-63, y 0-63): 1 of"),
        "{}",
        lines[1]
    );
}
