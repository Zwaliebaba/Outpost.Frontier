//! The sky tour (`tests/fixtures/sky_tour.txt`): the sky of every system,
//! ahead of the player and behind them, in the C++ client and in the port,
//! compared by record 0004's Tier C metric as the screenshot set is
//! (`screenshot_set.rs`).
//!
//! - `the_skies_match_the_cpp_clients`: each run's pictures. Two numbers are
//!   printed for each: the whole picture's, and the picture's without the
//!   HUD, which is the one judged: the HUD is judged in the other space
//!   runs, and its small text alone (thinner in the port, D1731) can pass
//!   the metric's half a percent. The HUD's rectangles are taken from the
//!   C++ client's interface tree, so a part of the port's HUD at another
//!   place still counts. Nothing else is left out. The glass of the canopy
//!   lies under one of them in the rear view, so its mean colour is compared
//!   by itself (PT300). The pictures side by side and `report.md` go into
//!   `report/` of the root.
//! - `every_system_has_its_place`: the list against `universe.ini`.
//!
//! `OUTPOST_TOUR_ROOT` names the folder of the job `tour`, with each
//! run's output in `cpp/<run>` and `port/<run>`; without it the first test
//! prints a notice and returns.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use neuron_client::render::compare::{STARTING, compare};
use neuron_core::image::{RgbImage, write};

#[path = "support/pictures.rs"]
mod pictures;
#[path = "support/tour.rs"]
mod tour;

use pictures::{TILES_BELOW_SHARE, load, shot, side_by_side, worst_tiles};
use tour::{compare_without, content, numbers, records_line, window_rects};

/// One line of the list.
#[derive(Debug)]
struct Run {
    name: String,
    system: String,
    pos: [f32; 3],
    rotate: [f32; 3],
    script: String,
    judged: bool,
    /// What lies ahead, and why the run is only reported.
    ahead: String,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn parse_runs(text: &str) -> Vec<Run> {
    let triple = |s: &str| -> [f32; 3] {
        let v: Vec<f32> = s
            .split(',')
            .map(|x| x.parse().unwrap_or_else(|_| panic!("a number in {s:?}")))
            .collect();
        v.try_into()
            .unwrap_or_else(|_| panic!("three numbers in {s:?}"))
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            assert!(f.len() >= 7, "sky_tour.txt: seven fields in {l:?}");
            Run {
                name: f[0].to_owned(),
                system: f[1].to_owned(),
                pos: triple(f[2]),
                rotate: triple(f[3]),
                script: f[4].to_owned(),
                judged: match f[5] {
                    "judged" => true,
                    "reported" => false,
                    other => panic!("sky_tour.txt: unknown verdict {other:?}"),
                },
                ahead: f[6..].join(" "),
            }
        })
        .collect()
}

fn runs() -> Vec<Run> {
    parse_runs(&fs::read_to_string(fixtures().join("sky_tour.txt")).expect("sky_tour.txt"))
}

/// The labels of a script's dumps, in order.
fn labels(script: &str) -> Vec<String> {
    let path = fixtures().join("sky_tour").join(script);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .filter_map(|l| l.trim().strip_prefix("dump "))
        .map(str::to_owned)
        .collect()
}

/// The canopy's glass in the rear view's picture: left, right (not in it),
/// top and bottom (not in it).
const GLASS: [usize; 4] = [480, 545, 570, 625];

/// The most a channel of the glass's mean colour may differ. Where the port
/// had the other library's glass the red was 38 to 69 off, and else no more
/// than a rounding.
const GLASS_OFF: f64 = 3.0;

/// The mean colour of the canopy's glass; none in a smaller picture.
fn glass(image: &RgbImage) -> Option<[f64; 3]> {
    let [x0, x1, y0, y1] = GLASS;
    let (width, height) = (image.width as usize, image.height as usize);
    if width < x1 || height < y1 {
        return None;
    }
    let pixels = image.rgb.as_chunks::<3>().0;
    let mut sum = [0.0; 3];
    for pixel in (y0..y1).flat_map(|y| &pixels[y * width + x0..y * width + x1]) {
        for (s, c) in sum.iter_mut().zip(pixel) {
            *s += f64::from(*c);
        }
    }
    let count = ((x1 - x0) * (y1 - y0)) as f64;
    Some(sum.map(|s| s / count))
}

/// The two clients' glass when it differs, for the report.
fn other_glass(cpp: &RgbImage, port: &RgbImage) -> Option<String> {
    let (c, p) = (glass(cpp)?, glass(port)?);
    let other = c.iter().zip(&p).any(|(c, p)| (c - p).abs() > GLASS_OFF);
    other.then(|| format!("the canopy's glass is {p:.0?}, the C++ client's {c:.0?}"))
}

#[test]
fn the_skies_match_the_cpp_clients() {
    let Some(root) = std::env::var_os("OUTPOST_TOUR_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_TOUR_ROOT is not set: the skies are not compared");
        return;
    };
    let out = root.join("report");
    fs::create_dir_all(&out).expect("the report folder");
    let mut report = String::from(
        "## The sky tour\n\n\
         Record 0004's Tier C metric: t = 8, p = 0.5 %, m = 1.5. Judged is the picture without \
         the HUD's windows (the C++ client's rectangles): the other space runs judge the HUD, \
         and its small text alone (D1731) can pass the metric. Each picture in `report/` shows \
         the C++ client's, the port's and the difference without the HUD.\n\n\
         | Run | Ahead | Shot | Verdict | Whole picture | Without the HUD | Result |\n\
         | --- | --- | --- | --- | --- | --- | --- |\n",
    );
    let (mut failed, mut passes, mut compared) = (Vec::new(), 0, 0);
    let runs = runs();
    for run in &runs {
        let (cpp_dir, port_dir) = (
            root.join("cpp").join(&run.name),
            root.join("port").join(&run.name),
        );
        let verdict = if run.judged { "judged" } else { "reported" };
        for label in labels(&run.script) {
            let name = format!("{}-{label}", run.name);
            let result = (|| {
                let c = shot(&cpp_dir, &label).ok_or("the C++ client took no such shot")?;
                let p = shot(&port_dir, &label).ok_or("the port took no such shot")?;
                let (c, p) = (load(&c)?, load(&p)?);
                let whole = compare(&c, &p, STARTING).map_err(|e| e.to_string())?;
                let tree = fs::read_to_string(cpp_dir.join("tree.jsonl"))
                    .map_err(|e| format!("the C++ client's tree: {e}"))?;
                let rects = window_rects(&tree, &label, (c.width, c.height));
                if rects.is_empty() {
                    return Err("the C++ client's tree has no HUD".to_owned());
                }
                let sky = compare_without(&c, &p, &rects)?;
                Ok((c, p, whole, sky, rects))
            })();
            let head = format!("| {} | {} | {label} | {verdict} |", run.name, run.ahead);
            match result {
                Err(why) => {
                    println!("{name}: {why}");
                    let _ = writeln!(report, "{head} | | {why} |");
                    if run.judged {
                        failed.push(format!("{name}: {why}"));
                    }
                }
                Ok((c, p, whole, without, rects)) => {
                    let sky = &without.result;
                    compared += 1;
                    let glass = (label == "behind").then(|| other_glass(&c, &p)).flatten();
                    let passed = sky.passed && glass.is_none();
                    passes += u32::from(passed);
                    let mut outcome = if passed { "passes" } else { "fails" }.to_owned();
                    if let Some(glass) = &glass {
                        let _ = write!(outcome, ": {glass}");
                    }
                    let covered = without.left_out as f64 * 100.0 / whole.pixels as f64;
                    println!(
                        "{name}: whole {}; without the HUD ({covered:.1} % of it) {}; {outcome} ({verdict}; {})",
                        numbers(&whole),
                        numbers(sky),
                        run.ahead
                    );
                    let _ = writeln!(
                        report,
                        "{head} {} | {} | {outcome} |",
                        numbers(&whole),
                        numbers(sky)
                    );
                    println!(
                        "  records: {}",
                        records_line(&cpp_dir, &port_dir, "scenedump", &label)
                    );
                    if run.judged
                        && let Some(glass) = &glass
                    {
                        failed.push(format!("{name}: {glass}"));
                    }
                    let share = sky.mismatched as f64 * 100.0 / sky.pixels as f64;
                    if !sky.passed {
                        let windows: Vec<String> = rects
                            .iter()
                            .map(|(n, [x0, x1, y0, y1])| format!("{n} x {x0}-{x1} y {y0}-{y1}"))
                            .collect();
                        println!("  left out: {}", windows.join("; "));
                        if share < TILES_BELOW_SHARE {
                            for line in worst_tiles(&name, &without.cpp, &without.port) {
                                println!("  {line}");
                            }
                        }
                        if run.judged {
                            failed.push(format!("{name}: {}", numbers(sky)));
                        }
                    }
                    let (w, h, bgra) = side_by_side([&c, &p, &sky.difference]);
                    match write::png(w, h, &bgra) {
                        Ok(png) => {
                            let _ = fs::write(out.join(format!("{name}.png")), png);
                        }
                        Err(e) => println!("{name}: the picture was not written ({e:?})"),
                    }
                }
            }
        }
    }
    let sum = format!(
        "{} runs, {compared} pictures compared, {passes} pass",
        runs.len()
    );
    println!("{sum}");
    let _ = writeln!(report, "\n{sum}.");
    fs::write(out.join("report.md"), &report).expect("report.md");
    assert!(
        failed.is_empty(),
        "skies outside record 0004's metric: {failed:#?}"
    );
}

/// Every system of `universe.ini` is in the list, each run once and with a
/// script that takes shots, and no place is the origin, where most suns are.
#[test]
fn every_system_has_its_place() {
    let runs = runs();
    let names: BTreeSet<&str> = runs.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names.len(), runs.len(), "a run is named twice");
    for r in &runs {
        assert!(!labels(&r.script).is_empty(), "{}: no dumps", r.name);
        assert!(r.pos.iter().any(|&x| x != 0.0), "{}: the origin", r.name);
        assert!(r.rotate.iter().all(|x| x.abs() < 360.0), "{}", r.name);
        assert!(!r.ahead.is_empty(), "{}", r.name);
    }
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data/UNIVERSE/universe.ini");
    let Ok(text) = fs::read(&path) else {
        println!("notice: outdir/ has no universe.ini; the systems are not checked");
        return;
    };
    let text = String::from_utf8_lossy(&text);
    let mut systems = BTreeSet::new();
    let mut section = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[') {
            section = name.trim_end_matches(']').to_ascii_lowercase();
        } else if let Some((key, value)) = line.split_once('=')
            && section == "system"
            && key.trim().eq_ignore_ascii_case("nickname")
        {
            systems.insert(value.trim().to_ascii_lowercase());
        }
    }
    assert!(systems.len() > 50, "{}", systems.len());
    let toured: BTreeSet<String> = runs.iter().map(|r| r.system.to_ascii_lowercase()).collect();
    assert_eq!(toured, systems, "the list's systems and the universe's");
}

/// PT300: glass of the other library is found, though the HUD's rectangles
/// cover it.
#[test]
fn the_glass_is_compared_by_itself() {
    let filled = |colour: [u8; 3]| RgbImage {
        width: 1024,
        height: 768,
        rgb: colour.repeat(1024 * 768),
    };
    // fr09's, in the C++ client and in the port that day.
    let (cpp, port) = (filled([51, 46, 37]), filled([89, 51, 24]));
    assert_eq!(glass(&cpp), Some([51.0, 46.0, 37.0]));
    assert_eq!(
        other_glass(&cpp, &port).as_deref(),
        Some("the canopy's glass is [89, 51, 24], the C++ client's [51, 46, 37]")
    );
    assert_eq!(other_glass(&cpp, &filled([53, 45, 37])), None);
}

/// A tree as `oracle_mode.cpp` writes it, cut to a panel with a frame's mesh
/// and a text, a window that only holds hidden and empty controls, and a
/// text alone.
const TREE: &str = r#"{"frame":9,"rec":"dump","dump":2,"label":"before","nodes":0}
{"frame":252,"rec":"dump","dump":3,"label":"ahead","nodes":7}
{"dump":3,"i":31,"p":-1,"d":0,"name":"HUD_Status","vis":true,"pos":["00000000","00000000","00000000"],"ctl":{"offset":["00000000","00000000","bf800000"],"half":["3e000000","3e000000","00000000"]}}
{"dump":3,"i":32,"p":31,"d":1,"name":"StatusBackground","vis":true,"pos":["00000000","00000000","00000000"],"ctl":{"offset":["3e800000","be800000","bf800000"],"half":["00000000","00000000","00000000"]}}
{"dump":3,"i":36,"p":31,"d":1,"name":"WeaponText0","vis":true,"pos":["00000000","00000000","bf800000"],"ctl":{"offset":["3e800000","be800000","00000000"],"half":["00000000","00000000","00000000"]},"text":"Gun","tc":{"w":"3e800000","h":"3c000000"}}
{"dump":3,"i":40,"p":-1,"d":0,"name":"HUD_CruiseProgress","vis":true,"pos":["00000000","00000000","00000000"],"ctl":{"offset":["00000000","00000000","bf800000"],"half":["00000000","00000000","00000000"]}}
{"dump":3,"i":41,"p":40,"d":1,"name":"CruiseProgressText","vis":true,"pos":["00000000","00000000","bf800000"],"ctl":{"offset":["be800000","be800000","00000000"],"half":["00000000","00000000","00000000"]},"text":null,"tc":{"w":"3e800000","h":"3c000000"}}
{"dump":3,"i":42,"p":40,"d":1,"name":"Hidden","vis":false,"pos":["00000000","00000000","bf800000"],"ctl":{"offset":["be800000","be800000","00000000"],"half":["3e800000","3e800000","00000000"]}}
{"dump":4,"i":43,"p":-1,"d":0,"name":"Later","vis":true,"pos":["00000000","00000000","bf800000"],"ctl":{"offset":["be800000","be800000","00000000"],"half":["3e800000","3e800000","00000000"]}}
"#;

#[test]
fn the_huds_rectangles_come_from_the_tree() {
    let rects = window_rects(TREE, "ahead", (1024, 768));
    // The interface's camera shows 994 pixels for a unit at depth 1. The
    // panel is an eighth of a unit to each side of (1/4, -1/4); the text,
    // from there a quarter to the right, ends further out.
    let [(name, rect)] = rects.as_slice() else {
        panic!("one window: {rects:?}");
    };
    assert_eq!(name, "HUD_Status");
    assert_eq!(*rect, [632, 1013, 504, 761]);
    assert!(window_rects(TREE, "behind", (1024, 768)).is_empty());
}

/// The numbers the clients give frames and instances do not tell two records
/// apart; that one has an instance and the other none does.
#[test]
fn a_record_keeps_whether_it_has_an_instance() {
    let line = |frame, instance| {
        content(&format!(
            r#"{{"frame":{frame},"rec":"fxobj","instance":{instance},"radius":20}}"#
        ))
    };
    assert_eq!(line(401, 77), line(402, 1204));
    assert_ne!(line(401, 77), line(401, -1));
}

/// What lies in a rectangle does not count, and the shares are those of the
/// pixels that do.
#[test]
fn the_rectangles_are_left_out_of_both_numbers() {
    let cpp = RgbImage {
        width: 100,
        height: 10,
        rgb: vec![50; 3000],
    };
    let mut port = cpp.clone();
    // Column 5's pixels, inside, and two outside, not next to each other.
    for i in (0..10).map(|y| y * 100 + 5).chain([50, 950]) {
        port.rgb[i * 3] = 150;
    }
    let rects = [("HUD".to_owned(), [-3, 9, 0, 99])];
    let Ok(sky) = compare_without(&cpp, &port, &rects) else {
        panic!("a comparison");
    };
    let r = &sky.result;
    assert_eq!((r.mismatched, r.pixels, sky.left_out), (2, 900, 100));
    assert!((r.mean_error - 200.0 / 900.0).abs() < 1e-9);
    assert!(r.passed, "2 of 900 is under half a percent");
    let everything = [("HUD".to_owned(), [0, 99, 0, 9])];
    assert!(compare_without(&cpp, &port, &everything).is_err());
}
