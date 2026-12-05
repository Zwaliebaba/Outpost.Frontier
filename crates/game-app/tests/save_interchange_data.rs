//! Gate G5.2 (decision O62): the save interchange matrix of
//! `tests/fixtures/save_matrix.txt`. Direction 1, the port loads the C++
//! build's save: for each save point the C++ client's run and the port's run
//! load the same user folder (the client-oracle job's recipes: the first
//! base's `AutoSave.fl`, moved to space by `SpaceSave`, or given a story
//! mission's start by `MissionSave`), and the port's `iclient.jsonl` equals
//! the C++ client's line for line up to the C++ run's last dump: the load's
//! character info, the base or system the save names, the mission it starts
//! and everything the server sends after.
//!
//! Direction 2, the C++ build loads the port's save: the job's
//! save-interchange job writes each point's save again through the port's
//! in-process server (apps/outpost-frontier's `tests/save_interchange_port.rs`),
//! then runs the C++ client (`x-<cpp>`) and the port's client (`y-<cpp>`) on
//! that identical file with the point's script cut 150 frames after the load.
//! The port's `iclient.jsonl` equals the C++ client's, line for line, up to
//! the C++ run's last dump. (The C++ client's run on its own start save is no
//! reference here: the port's save is written after the character select, so
//! it carries the select's play time and mission state.)
//!
//! The report (one row per point and direction: the IClient lines compared,
//! equal or the first difference) goes to
//! `oracle-out/save-interchange/report.md`, which the compare job adds to the
//! run's summary for the gate report (G5.6).
//!
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the job's output folder; without it the
//! test prints a notice. `OUTPOST_PORT_RUNS` names the port runs a branch's
//! job runs (unset or empty: all of them), in both directions (the port's
//! saves are written for those points only); a point whose port run did not
//! run is reported as such. A comparison that judges nothing fails, unless
//! every point of that direction is reported under a temporary row.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// One line of `save_matrix.txt`.
#[derive(Debug, PartialEq)]
struct Point {
    name: String,
    cpp: String,
    port: String,
    /// `None` when judged, else the temporary row the point is reported under.
    reported: Option<String>,
    /// Direction 2's verdict, the same.
    reported2: Option<String>,
}

fn parse_points(text: &str) -> Vec<Point> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            assert_eq!(f.len(), 5, "save_matrix.txt: {l}");
            Point {
                name: f[0].to_owned(),
                cpp: f[1].to_owned(),
                port: f[2].to_owned(),
                reported: (f[3] != "judged").then(|| f[3].to_owned()),
                reported2: (f[4] != "judged").then(|| f[4].to_owned()),
            }
        })
        .collect()
}

fn fixture() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/save_matrix.txt");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn lines(dir: &Path, file: &str) -> Vec<String> {
    fs::read_to_string(dir.join(file))
        .map(|t| t.lines().map(String::from).collect())
        .unwrap_or_default()
}

/// A record's `"frame"` field.
fn frame(line: &str) -> Option<u32> {
    let at = line.find("\"frame\":")? + 8;
    line[at..]
        .split([',', '}'])
        .next()
        .and_then(|f| f.parse().ok())
}

/// The frame of the run's last dump (`session.jsonl`'s last `dump` script
/// line), the end of the comparison.
fn last_dump(dir: &Path) -> Option<u32> {
    lines(dir, "session.jsonl")
        .iter()
        .rev()
        .filter(|l| l.contains("\"rec\":\"script\"") && l.contains("\"text\":\"dump "))
        .find_map(|l| frame(l))
}

/// The first difference of two record lists, if any.
fn first_difference(cpp: &[String], port: &[String]) -> Option<String> {
    for (i, (c, p)) in cpp.iter().zip(port).enumerate() {
        if c != p {
            // The next lines of both, for the cause.
            let next = |side: &[String]| {
                side.iter()
                    .skip(i + 1)
                    .take(4)
                    .map(|l| format!("\n      {l}"))
                    .collect::<String>()
            };
            return Some(format!(
                "line {}: C++ `{c}`, port `{p}`\n    C++ then:{}\n    port then:{}",
                i + 1,
                next(cpp),
                next(port)
            ));
        }
    }
    (cpp.len() != port.len()).then(|| {
        format!(
            "{} C++ lines, {} port lines; the first unmatched: `{}`",
            cpp.len(),
            port.len(),
            cpp.get(port.len())
                .or_else(|| port.get(cpp.len()))
                .map_or("", String::as_str)
        )
    })
}

#[test]
fn the_matrix_names_each_point_once_with_a_known_verdict() {
    let points = parse_points(&fixture());
    assert_eq!(points.len(), 16, "base, space and the 14 story missions");
    let mut names: Vec<&str> = points.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), points.len(), "a point named twice");
    for p in &points {
        assert_eq!(p.port, format!("port-{}", p.cpp), "{}", p.name);
        for row in p.reported.iter().chain(&p.reported2) {
            assert!(
                row.starts_with('D'),
                "{}: {row} is not a divergence row",
                p.name
            );
        }
    }
}

/// One direction's comparison over the matrix: for each point, the IClient
/// lines of the port's run `other(point)` against the C++ client's run
/// `reference(point)`, up to that C++ run's last dump; with `filtered` a
/// point whose port run is not in `OUTPOST_PORT_RUNS` is skipped. The
/// report's table rows, the judged count and the failures.
fn compare(
    root: &Path,
    reference: impl Fn(&Point) -> String,
    other: impl Fn(&Point) -> String,
    filtered: bool,
    verdict: impl Fn(&Point) -> Option<&String>,
    report: &mut String,
    failures: &mut Vec<String>,
) -> usize {
    let only = std::env::var("OUTPOST_PORT_RUNS").unwrap_or_default();
    let mut judged = 0usize;
    for p in parse_points(&fixture()) {
        let reported = verdict(&p).cloned();
        let shown = reported.as_deref().unwrap_or("judged");
        let run = other(&p);
        let cpp_run = reference(&p);
        let row = |report: &mut String, lines: &str, result: &str| {
            let _ = writeln!(
                report,
                "| {} | {cpp_run} | {run} | {shown} | {lines} | {result} |",
                p.name
            );
        };
        if filtered
            && only.split_whitespace().next().is_some()
            && !only.split_whitespace().any(|n| n == p.port)
        {
            println!(
                "{}: {} not run on this branch (OUTPOST_PORT_RUNS)",
                p.name, p.port
            );
            row(report, "", "not run on this branch");
            continue;
        }
        let (cpp, theirs) = (root.join(&cpp_run), root.join(&run));
        let Some(end) = last_dump(&cpp) else {
            failures.push(format!("{}: the C++ run {cpp_run} has no dump", p.name));
            row(report, "", "the C++ run has no dump");
            continue;
        };
        let upto = |dir: &Path| -> Vec<String> {
            lines(dir, "iclient.jsonl")
                .into_iter()
                .filter(|l| frame(l).is_some_and(|f| f <= end))
                .collect()
        };
        let (c, q) = (upto(&cpp), upto(&theirs));
        if c.is_empty() {
            failures.push(format!(
                "{}: the C++ run {cpp_run} has no IClient lines",
                p.name
            ));
            row(report, "0", "the C++ run has no IClient lines");
            continue;
        }
        match first_difference(&c, &q) {
            None => {
                println!(
                    "{} ({run}): {} IClient lines equal to frame {end}",
                    p.name,
                    c.len()
                );
                row(report, &c.len().to_string(), "equal");
                if reported.is_none() {
                    judged += 1;
                }
            }
            Some(diff) => {
                println!("{} ({run}): {diff}", p.name);
                row(
                    report,
                    &c.len().to_string(),
                    &diff.replace('|', "\\|").replace('\n', " "),
                );
                if reported.is_none() {
                    failures.push(format!("{} ({run}): {diff}", p.name));
                }
            }
        }
    }
    judged
}

/// Both directions of the matrix, one report.
#[test]
fn the_saves_interchange_both_ways() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: the save matrix is not compared");
        return;
    };
    let mut report = String::from(
        "## Gate G5.2: save interchange\n\nDirection 1, the port loads the C++ build's save: \
         the port's IClient log against the C++ client's, up to the C++ run's last dump.\n\n\
         | point | C++ run | port run | verdict | IClient lines | result |\n|---|---|---|---|---|---|\n",
    );
    let mut failures = Vec::new();
    let judged = compare(
        &root,
        |p| p.cpp.clone(),
        |p| p.port.clone(),
        true,
        |p| p.reported.as_ref(),
        &mut report,
        &mut failures,
    );
    report.push_str(
        "\nDirection 2, the C++ build loads the port's save: on the port's save, the port's \
         IClient log (`y-<cpp>`) against the C++ client's (`x-<cpp>`), both with the point's \
         script cut 150 frames after the load, up to the C++ run's last dump.\n\n\
         | point | C++ run | port run | verdict | IClient lines | result |\n\
         |---|---|---|---|---|---|\n",
    );
    let judged2 = compare(
        &root,
        |p| format!("x-{}", p.cpp),
        |p| format!("y-{}", p.cpp),
        true,
        |p| p.reported2.as_ref(),
        &mut report,
        &mut failures,
    );
    let out = root.join("save-interchange");
    let _ = fs::create_dir_all(&out);
    let _ = fs::write(out.join("report.md"), &report);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(judged > 0, "direction 1 judged no point");
    // While every point of a direction is reported nothing is judged.
    let any_judged2 = parse_points(&fixture())
        .iter()
        .any(|p| p.reported2.is_none());
    assert!(judged2 > 0 || !any_judged2, "direction 2 judged no point");
}
