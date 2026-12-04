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
/// `layout.jsonl` (`scenedump` and its `spacecam` and `spaceobj` records,
/// the escorts' draw, D1435): for each reported scene of a space run, the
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
        if !label.starts_with("approach") {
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
                    "  {side} camera pos {} orient {} fov {} range {}",
                    field(l, "pos"),
                    field(l, "orient"),
                    field(l, "half_fov_x"),
                    field(l, "range")
                );
            }
            let ships: Vec<&String> = recs
                .iter()
                .filter(|l| l.contains(r#""rec":"spaceobj""#) && field(l, "kind") == "1")
                .collect();
            let drawn = ships
                .iter()
                .filter(|l| field(l, "queued") == "true")
                .count();
            println!("  {side} ships: {} looked at, {drawn} drawn", ships.len());
            for l in ships {
                println!(
                    "    id {} pos {} dist {} drawn {} lod {} render {}{}",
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
