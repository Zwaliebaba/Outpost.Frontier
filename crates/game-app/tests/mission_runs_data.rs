//! Gate G5.3 (decision O62): the story missions' runs. For each mission the
//! client-oracle job's `MissionSave` recipe makes a start save, the C++
//! client runs `mission_start.txt` on it (runs `m01a` to `m13`) and the
//! port's client runs the same script from the same user folder (`port-m01a`
//! to `port-m13`, listed in `tests/fixtures/port_runs.txt`, whose session
//! and trees `port_runs_data.rs` judges). This test judges the rest:
//!
//! - `iclient.jsonl`: every IClient call up to the run's last dump, line for
//!   line (the server's messages to the client: the mission's start, its
//!   objectives, the room's characters and behaviours);
//! - `audio.jsonl`: every sound record up to the same frame.
//!
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the job's output folder; without it
//! the test prints a notice. A comparison that judges nothing fails: each
//! C++ run must have IClient lines.

use std::fs;
use std::path::{Path, PathBuf};

/// The missions' runs, in story order.
const MISSIONS: [&str; 14] = [
    "m01a", "m01b", "m02", "m03", "m04", "m05", "m06", "m07", "m08", "m09", "m10", "m11", "m12",
    "m13",
];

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

/// The records of `file` at or before `end`.
fn upto(dir: &Path, file: &str, end: u32) -> Vec<String> {
    lines(dir, file)
        .into_iter()
        .filter(|l| frame(l).is_some_and(|f| f <= end))
        .collect()
}

/// The first difference of two record lists, if any.
fn first_difference(cpp: &[String], port: &[String]) -> Option<String> {
    for (i, (c, p)) in cpp.iter().zip(port).enumerate() {
        if c != p {
            return Some(format!("line {}:\n  C++:  {c}\n  port: {p}", i + 1));
        }
    }
    (cpp.len() != port.len()).then(|| {
        format!(
            "{} C++ lines, {} port lines; the first unmatched: {}",
            cpp.len(),
            port.len(),
            cpp.get(port.len())
                .or_else(|| port.get(cpp.len()))
                .map_or("", String::as_str)
        )
    })
}

#[test]
fn the_mission_runs_equal_the_cpp_clients() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: the mission runs are not compared");
        return;
    };
    let mut failures = Vec::new();
    let mut judged = 0usize;
    for mission in MISSIONS {
        let cpp = root.join(mission);
        let port = root.join(format!("port-{mission}"));
        let Some(end) = last_dump(&cpp) else {
            failures.push(format!("{mission}: the C++ run has no dump"));
            continue;
        };
        for file in ["iclient.jsonl", "audio.jsonl"] {
            let c = upto(&cpp, file, end);
            let p = upto(&port, file, end);
            if file == "iclient.jsonl" && c.is_empty() {
                failures.push(format!("{mission}: the C++ run has no IClient lines"));
                continue;
            }
            judged += c.len();
            match first_difference(&c, &p) {
                Some(d) => failures.push(format!("{mission} {file}: {d}")),
                None => println!(
                    "{mission} {file}: {} records equal up to frame {end}",
                    c.len()
                ),
            }
        }
    }
    assert!(judged > 0, "no mission record was judged");
    assert!(
        failures.is_empty(),
        "{} of the mission comparisons differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
