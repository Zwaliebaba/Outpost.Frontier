//! The base tour (`tests/fixtures/base_tour.txt`): the rooms of a part of
//! the bases in the C++ client and in the port, compared by record 0004's
//! Tier C metric as the sky tour's places are (`sky_tour.rs`).
//!
//! - `the_rooms_match_the_cpp_clients`: each run's pictures, two of a room.
//!   Two numbers are printed for each: the whole picture's, and the one
//!   without the interface's windows, which is judged: the other base runs
//!   judge the windows, and their small text alone can pass the metric's
//!   half a percent (D1731). Beside them the log counts the records of each
//!   dump by kind and gives the first sound call and the first room record
//!   that differ.
//! - `every_run_enters_its_rooms`: the list against the scripts and the
//!   bases' files.
//!
//! The job runs the C++ client with Direct3D's software vertex pipeline: the
//! runner's display driver computes spot lights by a formula of its own (D1732).
//!
//! `OUTPOST_TOUR_ROOT` names the folder of the job `tour`, with each run's
//! output in `cpp/<run>` and `port/<run>`; without it the first test prints
//! a notice and returns.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use neuron_client::render::compare::{STARTING, compare};
use neuron_core::image::write;

#[path = "support/pictures.rs"]
mod pictures;
#[path = "support/tour.rs"]
mod tour;

use pictures::{TILES_BELOW_SHARE, load, shot, side_by_side, worst_tiles};
use tour::{compare_without, content, numbers, raw, records_line, window_rects};

/// One line of the list.
#[derive(Debug)]
struct Run {
    name: String,
    system: String,
    base: String,
    rooms: usize,
    script: String,
    judged: bool,
    /// What it is, and why the run is only reported.
    what: String,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn runs() -> Vec<Run> {
    fs::read_to_string(fixtures().join("base_tour.txt"))
        .expect("base_tour.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            assert!(f.len() >= 7, "base_tour.txt: seven fields in {l:?}");
            Run {
                name: f[0].to_owned(),
                system: f[1].to_owned(),
                base: f[2].to_owned(),
                rooms: f[3].parse().unwrap_or_else(|_| panic!("a number in {l:?}")),
                script: f[4].to_owned(),
                judged: match f[5] {
                    "judged" => true,
                    "reported" => false,
                    other => panic!("base_tour.txt: unknown verdict {other:?}"),
                },
                what: f[6..].join(" "),
            }
        })
        .collect()
}

/// The labels of a script's dumps, in order.
fn labels(script: &str) -> Vec<String> {
    let path = fixtures().join("base_tour").join(script);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .filter_map(|l| l.trim().strip_prefix("dump "))
        .map(str::to_owned)
        .collect()
}

/// The first record of `file` that differs between the runs but for the
/// numbers of the frame and the engine's instance, of the kinds that begin
/// with `kind`; how many are the same before it.
fn first_difference(cpp: &Path, port: &Path, file: &str, kind: &str) -> String {
    let read = |dir: &Path| -> Vec<String> {
        fs::read_to_string(dir.join(file))
            .unwrap_or_default()
            .lines()
            .filter(|l| raw(l, "rec").is_some_and(|r| r.trim_matches('"').starts_with(kind)))
            .map(str::to_owned)
            .collect()
    };
    let (c, p) = (read(cpp), read(port));
    let same = c
        .iter()
        .zip(&p)
        .take_while(|(c, p)| content(c) == content(p))
        .count();
    if same == c.len() && same == p.len() {
        return format!("all {same} the same");
    }
    let cut =
        |l: Option<&String>| l.map_or_else(|| "none".to_owned(), |l| l.chars().take(260).collect());
    format!(
        "{same} the same of {}/{}, then\n    C++  {}\n    port {}",
        c.len(),
        p.len(),
        cut(c.get(same)),
        cut(p.get(same))
    )
}

#[test]
fn the_rooms_match_the_cpp_clients() {
    let Some(root) = std::env::var_os("OUTPOST_TOUR_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_TOUR_ROOT is not set: the rooms are not compared");
        return;
    };
    let out = root.join("report");
    fs::create_dir_all(&out).expect("the report folder");
    let mut report = String::from(
        "## The base tour\n\n\
         Record 0004's Tier C metric: t = 8, p = 0.5 %, m = 1.5. Judged is the picture without \
         the interface's windows (the C++ client's rectangles), which the other base runs judge. \
         Each picture in `report/` shows the C++ client's, the port's and the difference without \
         the windows.\n\n\
         | Run | What | Shot | Verdict | Whole picture | Without the windows | Result |\n\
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
                let room = compare_without(&c, &p, &rects)?;
                Ok::<_, String>((c, p, whole, room))
            })();
            let head = format!("| {} | {} | {label} | {verdict} |", run.name, run.what);
            match result {
                Err(why) => {
                    println!("{name}: {why}");
                    let _ = writeln!(report, "{head} | | {why} |");
                    if run.judged {
                        failed.push(format!("{name}: {why}"));
                    }
                }
                Ok((c, p, whole, without)) => {
                    let room = &without.result;
                    compared += 1;
                    passes += u32::from(room.passed);
                    let outcome = if room.passed { "passes" } else { "fails" };
                    let covered = without.left_out as f64 * 100.0 / whole.pixels as f64;
                    println!(
                        "{name}: whole {}; without the windows ({covered:.1} % of it) {}; \
                         {outcome} ({verdict}; {})",
                        numbers(&whole),
                        numbers(room),
                        run.what
                    );
                    let _ = writeln!(
                        report,
                        "{head} {} | {} | {outcome} |",
                        numbers(&whole),
                        numbers(room)
                    );
                    println!(
                        "  records: {}",
                        records_line(&cpp_dir, &port_dir, "roomdump", &label)
                    );
                    if !room.passed {
                        let share = room.mismatched as f64 * 100.0 / room.pixels as f64;
                        if share < TILES_BELOW_SHARE {
                            for line in worst_tiles(&name, &without.cpp, &without.port) {
                                println!("  {line}");
                            }
                        }
                        if run.judged {
                            failed.push(format!("{name}: {}", numbers(room)));
                        }
                    }
                    let (w, h, bgra) = side_by_side([&c, &p, &room.difference]);
                    match write::png(w, h, &bgra) {
                        Ok(png) => {
                            let _ = fs::write(out.join(format!("{name}.png")), png);
                        }
                        Err(e) => println!("{name}: the picture was not written ({e:?})"),
                    }
                }
            }
        }
        for (what, file, kind) in [
            ("sound calls", "audio.jsonl", "snd"),
            ("rooms' records", "layout.jsonl", "room"),
        ] {
            println!(
                "{} {what}: {}",
                run.name,
                first_difference(&cpp_dir, &port_dir, file, kind)
            );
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
        "rooms outside record 0004's metric: {failed:#?}"
    );
}

/// Each run is named once, its base is the universe's base of that name in
/// that system, and its script dumps two views of each of its rooms.
#[test]
fn every_run_enters_its_rooms() {
    let runs = runs();
    let names: BTreeSet<&str> = runs.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names.len(), runs.len(), "a run is named twice");
    for r in &runs {
        let labels = labels(&r.script);
        assert_eq!(labels.len(), 2 * r.rooms, "{}: {labels:?}", r.name);
        for pair in labels.chunks(2) {
            assert_eq!(pair[1], format!("{}-later", pair[0]), "{}", r.name);
        }
        assert_eq!(r.base, format!("{}_Base", r.name), "{}", r.name);
    }
    let outdir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data");
    let Ok(universe) = fs::read(outdir.join("UNIVERSE/universe.ini")) else {
        println!("notice: outdir/ has no universe.ini; the bases are not checked");
        return;
    };
    let universe = String::from_utf8_lossy(&universe).to_ascii_lowercase();
    let value = |section: &str, key: &str| {
        section.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().to_owned())
        })
    };
    for r in &runs {
        let base = universe
            .split("[base]")
            .skip(1)
            .map(|s| s.split('[').next().unwrap_or(s))
            .find(|s| value(s, "nickname").as_deref() == Some(&r.base.to_ascii_lowercase()))
            .unwrap_or_else(|| panic!("{}: no such base", r.base));
        assert_eq!(value(base, "system").as_deref(), Some(r.system.as_str()));
    }
}
