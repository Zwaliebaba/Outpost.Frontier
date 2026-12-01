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
//! - `audio.jsonl`: every sound record before the script's `quit` (the
//!   port's quit makes none of the C++ quit's sound calls yet, D1715), but
//!   the intro base's at frame 0, which the port does not enter yet (D1107:
//!   the records are left out of both runs, the count is printed and the
//!   C++ run's `seq` numbers are taken down by it).
//!
//! The server's random draws differ from the C++'s once the client has
//! drawn from the CRT's `rand`, which the C++ client and its in-process
//! server share (D1421, temporary until the shared state is ported). Where
//! a run reaches a record that such a draw decides, [`SHARED_RAND`] ends
//! its IClient comparison at that frame and the test prints how many
//! records it left out. Until D1421 closes, the later scripted steps of a
//! run that waits on such a draw are only known to come in the same order,
//! not at the same frame.
//!
//! A run whose scene scripts start deformable IK (not ported yet, D1713)
//! ends its sound comparison at the first frame that IK decides
//! ([`NO_IK`]).
//!
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the job's output folder; without it
//! the test prints a notice. A comparison that judges nothing fails: each
//! C++ run must have IClient lines.

use std::fs;
use std::path::{Path, PathBuf};

/// D1421: the first frame whose IClient records a server `rand()` draw
/// decides, per run. m03: the bar's population after the move to room
/// 2284315719 (its fourth character's costume, script and placement).
const SHARED_RAND: [(&str, u32); 1] = [("m03", 1695)];

/// D1713: the first frame whose sound records a scene script's IK event
/// decides, per run. The port's DEFORMABLE does not start IK, so a
/// `START_IK` event never goes active and its end time is no stop time of
/// the scene: the update the C++ makes there (with its sounds' attenuation
/// snaps) is missing. m03: `START_IK` of `Char_Trent` in Lonnigan's
/// Cityscape scene, ending 2.984 s into it.
const NO_IK: [(&str, u32); 1] = [("m03", 284)];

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

/// The frame of the run's `quit` script line.
fn quit(dir: &Path) -> Option<u32> {
    lines(dir, "session.jsonl")
        .iter()
        .find(|l| l.contains("\"rec\":\"script\"") && l.contains("\"text\":\"quit\""))
        .and_then(|l| frame(l))
}

/// The records of `file` at or before `end`.
fn upto(dir: &Path, file: &str, end: u32) -> Vec<String> {
    lines(dir, file)
        .into_iter()
        .filter(|l| frame(l).is_some_and(|f| f <= end))
        .collect()
}

/// The D1107 mask: the intro base's audio, at frame 0, left out, and the
/// `seq` numbers of the sound calls after it taken down by the calls left
/// out.
fn without_intro_base(file: &str, records: Vec<String>) -> (Vec<String>, usize) {
    if file != "audio.jsonl" {
        return (records, 0);
    }
    let (masked, kept): (Vec<String>, Vec<String>) =
        records.into_iter().partition(|l| frame(l) == Some(0));
    let calls = masked.iter().filter(|l| l.contains("\"seq\":")).count();
    let kept = kept.into_iter().map(|l| renumber(&l, calls)).collect();
    (kept, masked.len())
}

/// The record with its `"seq"` number taken down by `by`.
fn renumber(line: &str, by: usize) -> String {
    let Some(at) = line.find("\"seq\":").map(|a| a + 6) else {
        return line.to_string();
    };
    let digits = line[at..].bytes().take_while(u8::is_ascii_digit).count();
    let Ok(seq) = line[at..at + digits].parse::<usize>() else {
        return line.to_string();
    };
    format!(
        "{}{}{}",
        &line[..at],
        seq.saturating_sub(by),
        &line[at + digits..]
    )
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
        // The sound records stop before the quit (D1715).
        let audio_end = quit(&cpp).map_or(end, |q| end.min(q.saturating_sub(1)));
        for file in ["iclient.jsonl", "audio.jsonl"] {
            let rand_cut = SHARED_RAND
                .iter()
                .find(|(m, _)| *m == mission)
                .map(|&(_, f)| f);
            let ik_cut = NO_IK.iter().find(|(m, _)| *m == mission).map(|&(_, f)| f);
            let last = if file == "audio.jsonl" {
                match ik_cut {
                    Some(cut) => {
                        let left = upto(&cpp, file, audio_end)
                            .iter()
                            .filter(|l| frame(l).is_some_and(|f| f >= cut))
                            .count();
                        println!("{mission} {file} masks: D1713 {left} records from frame {cut}");
                        audio_end.min(cut - 1)
                    }
                    None => audio_end,
                }
            } else if let Some(cut) = rand_cut {
                let left = upto(&cpp, file, end)
                    .iter()
                    .filter(|l| frame(l).is_some_and(|f| f >= cut))
                    .count();
                println!("{mission} {file} masks: D1421 {left} records from frame {cut}");
                end.min(cut - 1)
            } else {
                end
            };
            let (c, c_masked) = without_intro_base(file, upto(&cpp, file, last));
            let (p, p_masked) = without_intro_base(file, upto(&port, file, last));
            if c_masked + p_masked > 0 {
                println!("{mission} {file} masks: port D1107 {p_masked}; C++ D1107 {c_masked}");
            }
            if file == "iclient.jsonl" && c.is_empty() {
                failures.push(format!("{mission}: the C++ run has no IClient lines"));
                continue;
            }
            judged += c.len();
            match first_difference(&c, &p) {
                Some(d) => failures.push(format!("{mission} {file}: {d}")),
                None => println!(
                    "{mission} {file}: {} records equal up to frame {last}",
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
