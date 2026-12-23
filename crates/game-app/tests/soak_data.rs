//! The single-player soak's verdict (P6.6, decision O65 (4)): the port's
//! run of `soak.txt` (port-soak, in the port shards) or `soak_long.txt` (the
//! weekly `port-soak-long` job) judged by its memory record
//! (`memory.jsonl`, `game_app::oracle::memory`) and its session.
//!
//! The run must reach its `quit`, sample at the probe's cadence, and, after
//! the space load and a minute's warm-up, keep its private bytes under a
//! ceiling and their least-squares slope under a limit. The soak's cycle has
//! no combat, so the whole stretch is a quiet one (the combat runs' rise, the
//! conductor's read of 2026-12-18, is not a soak bound).
//!
//! The bounds are provisional: [`CEILING_MIB`] and [`SLOPE_MIB_PER_MINUTE`]
//! are generous first values that catch a gross leak; the first measured runs'
//! figures, which the test prints, go to the owner for the bounds that replace
//! them (as P6.2 does for the server).
//!
//! Beside the verdict the test prints the same figures for the bytes the
//! oracle run holds until it writes its files (the record's `held`) and
//! for the private bytes less those, the share that is the client's own,
//! with the renderer's counts at both ends (pipelines, textures made and
//! bytes uploaded; textures and buffers its backend and its model hold). They split
//! a rise between the oracle's buffers and the client; the verdict is still
//! on the private bytes.
//!
//! It also prints the renderer model's texture changes after the warm-up
//! (the run's port-only `textures.jsonl`), each with the script command
//! before it, so that a screen that keeps its textures shows by name.
//!
//! The client's log (`FLSpew.txt`, copied into the run's folder) is judged
//! too: "no error in the log" of the package. Every line but a notice must be
//! one of [`KNOWN`], and no more often than its row allows, so that a line
//! that is harmless once cannot hide a flood. The counts are printed.
//!
//! `OUTPOST_SOAK_DIR` names the run's folder; without it the test prints a
//! notice and returns.
//!
//! `the_memory_after_a_fight_is_printed` reads another run,
//! `OUTPOST_AFTER_FIGHT_DIR` (port-af1, `after_fight.txt`): Mission 1A's
//! fight with the Order, then the player idle. It prints the same figures
//! for the fight, the minute after it and the quiet stretch that follows,
//! to show whether a fight's rise ends with it. Nothing is judged.

use std::fs;
use std::path::Path;

/// The probe's cadence (`oracle::memory::EVERY`).
const EVERY: u32 = 300;
/// The oracle's frames a minute.
const MINUTE: u32 = 1800;
/// Provisional: the private bytes' ceiling after the warm-up, in MiB.
const CEILING_MIB: f64 = 1024.0;
/// Provisional: the private bytes' slope limit after the warm-up, in MiB a
/// minute.
const SLOPE_MIB_PER_MINUTE: f64 = 16.0;
/// Samples the verdict needs after the warm-up.
const MIN_SAMPLES: usize = 10;

const MIB: f64 = 1_048_576.0;

/// A line of the log that a soak may write: a part of it in lower case (the
/// log may write errors in capitals), how often in a run at most, and how
/// often more for each minute of it.
struct Known {
    part: &'static str,
    times: u32,
    a_minute: u32,
}

const fn known(part: &'static str, times: u32, a_minute: u32) -> Known {
    Known {
        part,
        times,
        a_minute,
    }
}

/// The lines that are the original data's or the script's own doing.
const KNOWN: [Known; 4] = [
    // Six systems of the original data (ep02, ep02c, ep03, ep03b, oe05 and
    // oe06) have no prefix; said at each load of the universe.
    known("has no msg_id_prefix information", 12, 0),
    // `LocationController.cpp`: a save in space has no start location.
    known("failed to get start location", 2, 0),
    // The script's own windows that stop the game.
    known("server tick paused by a neuronet modal", 1, 1),
    // The mission controller's end as the script quits.
    known("mission mission(", 2, 0),
];

/// The log's lines that are no notice, with each number as `#`, and how
/// often each is there, the first seen first.
fn log_lines(log: &str) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    for line in log.lines().map(str::trim) {
        if line.is_empty() || line.to_ascii_uppercase().contains(": NOTICE:") {
            continue;
        }
        let mut key = String::new();
        for c in line.chars() {
            if !c.is_ascii_digit() {
                key.push(c);
            } else if !key.ends_with('#') {
                key.push('#');
            }
        }
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some(known) => known.1 += 1,
            None => out.push((key, 1)),
        }
    }
    out
}

/// What is wrong with the log of a run of `minutes`: a line not in [`KNOWN`],
/// and a known one that came too often.
fn log_problems(lines: &[(String, u32)], minutes: u32) -> Vec<String> {
    let mut counts = [0; KNOWN.len()];
    let mut problems = Vec::new();
    for (line, n) in lines {
        let lower = line.to_ascii_lowercase();
        match KNOWN.iter().position(|k| lower.contains(k.part)) {
            Some(i) => counts[i] += n,
            None => problems.push(format!("the log has {n} times: {line}")),
        }
    }
    for (k, n) in KNOWN.iter().zip(counts) {
        let limit = k.times + k.a_minute * minutes;
        if n > limit {
            problems.push(format!(
                "the log has {n} times, {limit} allowed: {}",
                k.part
            ));
        }
    }
    problems
}

/// A field of a `mem` line, `None` when missing.
fn field(line: &str, key: &str) -> Option<u64> {
    let at = line.find(&format!("\"{key}\":"))? + key.len() + 3;
    let digits: String = line[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// A `mem` line's frame and private bytes.
fn sample(line: &str) -> Option<(u32, u64)> {
    sample_of(line, "private")
}

/// A `mem` line's frame and its field `key`.
fn sample_of(line: &str, key: &str) -> Option<(u32, u64)> {
    line.contains("\"rec\":\"mem\"").then_some(())?;
    Some((
        u32::try_from(field(line, "frame")?).ok()?,
        field(line, key)?,
    ))
}

/// The renderer's counts a `mem` line carries, as the split prints them.
const COUNTS: [&str; 8] = [
    "pipelines",
    "textures",
    "texture_bytes",
    "live_textures",
    "live_buffers",
    "live_buffer_bytes",
    "model_textures",
    "model_texture_bytes",
];

/// The split of a rise: the held bytes' figures, the private bytes'
/// less the held, and the renderer's counts at the first and last sample
/// from `from` on; `None` for lines without `held`.
fn split(memory: &str, from: u32) -> Option<String> {
    let mem: Vec<&str> = memory
        .lines()
        .filter(|l| l.contains("\"rec\":\"mem\""))
        .filter(|l| field(l, "frame").is_some_and(|f| f >= u64::from(from)))
        .collect();
    let held: Vec<(u32, u64)> = mem.iter().filter_map(|l| sample_of(l, "held")).collect();
    let own: Vec<(u32, u64)> = mem
        .iter()
        .filter_map(|l| Some((sample(l)?, field(l, "held")?)))
        .map(|((f, p), h)| (f, p.saturating_sub(h)))
        .collect();
    let (h, o) = (figures(&held, from)?, figures(&own, from)?);
    let counts = |l: &str| {
        COUNTS
            .map(|k| field(l, k).unwrap_or(0))
            .map(|v| v.to_string())
            .join("/")
    };
    Some(format!(
        "held {:.1} -> {:.1} MiB, slope {:.3} MiB a minute; private less held {:.1} -> {:.1} MiB, slope {:.3} MiB a minute; {} {} -> {}",
        h.first_mib,
        h.last_mib,
        h.slope_mib_per_minute,
        o.first_mib,
        o.last_mib,
        o.slope_mib_per_minute,
        COUNTS.join("/"),
        counts(mem.first()?),
        counts(mem.last()?)
    ))
}

/// The memory lines of the frames `from..to`.
fn between(memory: &str, from: u32, to: u32) -> String {
    memory
        .lines()
        .filter(|l| sample_frame(l).is_some_and(|f| (from..to).contains(&f)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The frame of the first `rec` record of `mission.jsonl` from frame `from`
/// on, for the trigger when one is given.
fn mission_frame(mission: &str, rec: &str, trigger: Option<u32>, from: u32) -> Option<u32> {
    let tag = format!("\"rec\":\"{rec}\"");
    mission
        .lines()
        .filter(|l| l.contains(&tag))
        .filter(|l| trigger.is_none_or(|t| field(l, "trigger") == Some(u64::from(t))))
        .filter_map(sample_frame)
        .find(|&f| f >= from)
}

/// The report on a run of `after_fight.txt`: the memory's figures in the
/// fight (from the `loaded` dump to the mission's trigger `d_order`, the
/// Order's last ship gone), the minute after it, and from there to the end
/// or to the mission's next change of state; then the quiet stretch's
/// texture changes.
fn after_fight(memory: &str, session: &str, mission: &str, textures: &str) -> Vec<String> {
    let Some(loaded) = dump_frame(session, "loaded") else {
        return vec!["no `loaded` dump".to_owned()];
    };
    let order = neuron_core::id::create_id(b"d_order");
    let Some(end) = mission_frame(mission, "fire", Some(order), loaded) else {
        return vec![format!("loaded f{loaded}; the fight did not end")];
    };
    let quiet = end + MINUTE;
    let stop = mission_frame(mission, "state", None, end).unwrap_or(u32::MAX);
    let mut out = vec![format!(
        "loaded f{loaded}, the fight's end f{end}, {}",
        if stop == u32::MAX {
            "the mission in its state to the end".to_owned()
        } else {
            format!("the mission's state changed at f{stop}")
        }
    )];
    for (name, from, to) in [
        ("fight", loaded, end),
        ("minute after", end, quiet),
        ("quiet", quiet, stop),
    ] {
        let part = between(memory, from, to);
        let samples: Vec<(u32, u64)> = part.lines().filter_map(sample).collect();
        let Some(f) = figures(&samples, from) else {
            out.push(format!("{name}: too few samples"));
            continue;
        };
        out.push(format!(
            "{name}: {} samples, private {:.1} -> {:.1} MiB, peak {:.1} MiB, slope {:.3} MiB a minute",
            f.samples, f.first_mib, f.last_mib, f.peak_mib, f.slope_mib_per_minute
        ));
        if let Some(split) = split(&part, from) {
            out.push(format!("{name}: {split}"));
        }
    }
    out.extend(
        texture_changes(textures, session, quiet)
            .into_iter()
            .take(40)
            .map(|c| format!("texture: {c}")),
    );
    out
}

/// The frame of the session's `dump` labelled `label`.
fn dump_frame(session: &str, label: &str) -> Option<u32> {
    let tag = format!("\"label\":\"{label}\"");
    session
        .lines()
        .find(|l| l.contains("\"rec\":\"dump\"") && l.contains(&tag))
        .and_then(sample_frame)
}

fn sample_frame(line: &str) -> Option<u32> {
    let at = line.find("\"frame\":")? + 8;
    line[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

/// The verdict's figures over the samples from `from` on.
#[derive(Debug, PartialEq)]
struct Figures {
    samples: usize,
    first_mib: f64,
    last_mib: f64,
    peak_mib: f64,
    slope_mib_per_minute: f64,
}

/// The figures of `samples` (frame, private bytes) from frame `from` on;
/// `None` with fewer than two.
fn figures(samples: &[(u32, u64)], from: u32) -> Option<Figures> {
    let kept: Vec<(f64, f64)> = samples
        .iter()
        .filter(|(f, _)| *f >= from)
        .map(|&(f, p)| (f64::from(f) / f64::from(MINUTE), p as f64 / MIB))
        .collect();
    if kept.len() < 2 {
        return None;
    }
    let n = kept.len() as f64;
    let mean_x = kept.iter().map(|k| k.0).sum::<f64>() / n;
    let mean_y = kept.iter().map(|k| k.1).sum::<f64>() / n;
    let covariance: f64 = kept.iter().map(|k| (k.0 - mean_x) * (k.1 - mean_y)).sum();
    let variance: f64 = kept.iter().map(|k| (k.0 - mean_x) * (k.0 - mean_x)).sum();
    Some(Figures {
        samples: kept.len(),
        first_mib: kept[0].1,
        last_mib: kept[kept.len() - 1].1,
        peak_mib: kept.iter().map(|k| k.1).fold(f64::MIN, f64::max),
        slope_mib_per_minute: covariance / variance,
    })
}

/// The cadence's gaps: each pair of consecutive samples not `EVERY` apart.
fn gaps(samples: &[(u32, u64)]) -> Vec<(u32, u32)> {
    samples
        .windows(2)
        .filter(|w| w[1].0 - w[0].0 != EVERY)
        .map(|w| (w[0].0, w[1].0))
        .collect()
}

/// A string field of a line, without unescaping; `None` when missing.
fn text_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.find(&format!("\"{key}\":\""))? + key.len() + 4;
    let rest = &line[at..];
    let mut end = 0;
    let bytes = rest.as_bytes();
    while end < bytes.len() && bytes[end] != b'"' {
        end += if bytes[end] == b'\\' { 2 } else { 1 };
    }
    rest.get(..end)
}

/// The texture changes from frame `from` on (`tex` lines), each with the
/// last script command at or before its frame (its waits left out).
fn texture_changes(textures: &str, session: &str, from: u32) -> Vec<String> {
    let commands: Vec<(u32, &str)> = session
        .lines()
        .filter(|l| l.contains("\"rec\":\"script\""))
        .filter_map(|l| Some((sample_frame(l)?, text_field(l, "text")?)))
        .filter(|(_, t)| !t.starts_with("wait"))
        .collect();
    textures
        .lines()
        .filter(|l| l.contains("\"rec\":\"tex\""))
        .filter_map(|l| {
            let frame = sample_frame(l)?;
            (frame >= from).then_some(())?;
            let added = l[l.find("\"added\":[")? + 9..].split(']').next()?;
            let removed = field(l, "removed")?;
            let live = field(l, "live")?;
            let before = commands
                .iter()
                .rev()
                .find(|(f, _)| *f <= frame)
                .map_or_else(|| "-".to_owned(), |(f, t)| format!("f{f} {t}"));
            Some(format!(
                "f{frame} after {before}: live {live}, added [{added}], removed {removed}"
            ))
        })
        .collect()
}

/// The verdict on the run in `dir`; the problems, empty when it passes.
fn verdict(dir: &Path) -> Vec<String> {
    let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
    let memory = read("memory.jsonl");
    let session = read("session.jsonl");
    let mut problems = Vec::new();
    if !session.contains("\"rec\":\"quit\"") {
        problems.push("the run did not reach its quit".to_string());
    }
    let samples: Vec<(u32, u64)> = memory.lines().filter_map(sample).collect();
    if let Some(gap) = gaps(&samples).first() {
        problems.push(format!(
            "the samples skip from frame {} to {}",
            gap.0, gap.1
        ));
    }
    let Some(space) = dump_frame(&session, "space") else {
        problems.push("no `space` dump".to_string());
        return problems;
    };
    let from = space + MINUTE;
    let changes = texture_changes(&read("textures.jsonl"), &session, from);
    for line in changes.iter().take(80) {
        println!("soak texture: {line}");
    }
    if changes.len() > 80 {
        println!("soak texture: {} more", changes.len() - 80);
    }
    match figures(&samples, from) {
        Some(f) => {
            println!(
                "soak from frame {from}: {} samples, private {:.1} -> {:.1} MiB, peak {:.1} MiB, slope {:.3} MiB a minute",
                f.samples, f.first_mib, f.last_mib, f.peak_mib, f.slope_mib_per_minute
            );
            if let Some(split) = split(&memory, from) {
                println!("soak from frame {from}: {split}");
            }
            if f.samples < MIN_SAMPLES {
                problems.push(format!("{} samples after the warm-up", f.samples));
            }
            if f.peak_mib > CEILING_MIB {
                problems.push(format!("private bytes peak {:.1} MiB", f.peak_mib));
            }
            if f.slope_mib_per_minute > SLOPE_MIB_PER_MINUTE {
                problems.push(format!(
                    "private bytes rise {:.3} MiB a minute",
                    f.slope_mib_per_minute
                ));
            }
        }
        None => problems.push("too few samples after the warm-up".to_string()),
    }
    let log = fs::read(dir.join("FLSpew.txt")).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    if log.trim().is_empty() {
        problems.push("no FLSpew.txt, or an empty one".to_string());
    }
    let lines = log_lines(&log);
    for (line, n) in &lines {
        println!("soak log: {n:>6} times {line}");
    }
    let minutes = samples.last().map_or(0, |s| s.0 / MINUTE);
    problems.extend(log_problems(&lines, minutes));
    problems
}

#[test]
fn the_logs_new_lines_and_floods_are_problems() {
    // One start of the client on the original data, as a local run of
    // `soak.txt` wrote it.
    let mut log = String::from(
        "Client\\LoginMgr.cpp(40) : NOTICE:General:Starting single player game.\n\
         Client\\Gf\\LocationController.cpp(88) : *** WARNING: Failed to get start location\n\
         mission Mission(2) (controller 7) ends\n",
    );
    for system in ["ep02", "ep03", "ep03b", "ep02c", "oe05", "oe06"] {
        log += &format!(
            "COMMON\\SYSTEMS.CPP(12) : *** ERROR: SYSTEM \"{system}\" HAS NO MSG_ID_PREFIX INFORMATION\n"
        );
    }
    let pause = "server tick paused by a NeuroNet modal (NN_Exit): depth 1\n";
    let judged = |log: &str| log_problems(&log_lines(log), 5);
    log += &pause.repeat(6);
    assert_eq!(judged(&log), Vec::<String>::new());
    // Six in five minutes pass, seven do not.
    let flood = log.clone() + pause;
    assert_eq!(
        judged(&flood),
        ["the log has 7 times, 6 allowed: server tick paused by a neuronet modal"]
    );
    // A panic and a new warning, counted without their numbers.
    let new = log
        + "a.rs(1) : *** PANIC: gone\nb.cpp(2) : *** WARNING: no 41\nb.cpp(2) : *** WARNING: no 7\n";
    assert_eq!(
        judged(&new),
        [
            "the log has 1 times: a.rs(#) : *** PANIC: gone",
            "the log has 2 times: b.cpp(#) : *** WARNING: no #",
        ]
    );
}

#[test]
fn the_soak_keeps_its_memory_bounded() {
    let Some(dir) = std::env::var_os("OUTPOST_SOAK_DIR") else {
        println!("OUTPOST_SOAK_DIR is unset: no soak run to judge");
        return;
    };
    let problems = verdict(Path::new(&dir));
    assert!(problems.is_empty(), "the soak: {problems:#?}");
}

#[test]
fn the_memory_after_a_fight_is_printed() {
    let Some(dir) = std::env::var_os("OUTPOST_AFTER_FIGHT_DIR") else {
        println!("OUTPOST_AFTER_FIGHT_DIR is unset: no run after a fight to print");
        return;
    };
    let dir = Path::new(&dir);
    let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
    let memory = read("memory.jsonl");
    if memory.is_empty() {
        println!("after fight: {} has no memory record", dir.display());
        return;
    }
    let (session, mission) = (read("session.jsonl"), read("mission.jsonl"));
    for line in after_fight(&memory, &session, &mission, &read("textures.jsonl")) {
        println!("after fight: {line}");
    }
}

#[test]
fn the_report_after_a_fight_splits_at_the_fights_end() {
    let order = neuron_core::id::create_id(b"d_order");
    let line = |f: u32| {
        // 1 MiB a sample in the fight (to f1000), then flat.
        let mib = 300 + u64::from(f.min(1000) / EVERY);
        format!(
            r#"{{"frame":{f},"rec":"mem","ws":1,"private":{},"held":0}}"#,
            mib << 20
        )
    };
    let memory = (1..=20)
        .map(|i| line(i * EVERY))
        .collect::<Vec<_>>()
        .join("\n");
    let session = "{\"frame\":250,\"rec\":\"dump\",\"label\":\"loaded\"}\n";
    let fire = |f: u32, t: u32| format!(r#"{{"frame":{f},"rec":"fire","trigger":{t},"event":1}}"#);
    let mission = [
        fire(400, order.wrapping_add(1)),
        fire(1000, order),
        r#"{"frame":5000,"rec":"state","from":1,"to":2}"#.to_owned(),
    ]
    .join("\n");
    let out = after_fight(&memory, session, &mission, "");
    assert_eq!(
        out[0],
        "loaded f250, the fight's end f1000, the mission's state changed at f5000"
    );
    let starts = |s: &str| out.iter().any(|l| l.starts_with(s));
    assert!(starts(
        "fight: 3 samples, private 301.0 -> 303.0 MiB, peak 303.0 MiB, slope 6.000 MiB"
    ));
    assert!(starts(
        "minute after: 6 samples, private 303.0 -> 303.0 MiB"
    ));
    // From f2800 to the state's change: f3000 to f4800.
    assert!(starts(
        "quiet: 7 samples, private 303.0 -> 303.0 MiB, peak 303.0 MiB, slope 0.000 MiB"
    ));
    assert_eq!(
        after_fight(&memory, session, "", ""),
        ["loaded f250; the fight did not end"]
    );
}

#[test]
fn the_figures_and_the_gaps_read_the_samples() {
    let mib = |m: u64| m << 20;
    let samples: Vec<(u32, u64)> = [(300, 300), (600, 310), (900, 400), (1200, 402), (1500, 404)]
        .iter()
        .map(|&(f, m)| (f, mib(m)))
        .collect();
    let f = figures(&samples, 900).expect("three samples");
    assert_eq!(f.samples, 3);
    assert_eq!((f.first_mib, f.last_mib, f.peak_mib), (400.0, 404.0, 404.0));
    // 2 MiB every 300 frames is 12 MiB a minute.
    assert!((f.slope_mib_per_minute - 12.0).abs() < 1e-9);
    assert!(gaps(&samples).is_empty());
    assert_eq!(gaps(&[(300, 0), (900, 0)]), [(300, 900)]);
    assert_eq!(
        sample(r#"{"frame":600,"rec":"mem","ws":5,"private":7}"#),
        Some((600, 7))
    );
    assert_eq!(sample(r#"{"frame":600,"rec":"dump"}"#), None);
    let session = "{\"frame\":100,\"rec\":\"script\",\"line\":5,\"text\":\"command USER_INVENTORY\",\"ok\":true}\n\
                   {\"frame\":100,\"rec\":\"script\",\"line\":6,\"text\":\"wait 120\",\"ok\":true}\n";
    let textures = "{\"frame\":90,\"rec\":\"tex\",\"live\":3,\"added\":[\"8x8/21/4\"],\"removed\":0}\n\
                    {\"frame\":130,\"rec\":\"tex\",\"live\":4,\"added\":[\"256x256/21/9\"],\"removed\":0}\n";
    assert_eq!(
        texture_changes(textures, session, 50),
        [
            "f90 after -: live 3, added [\"8x8/21/4\"], removed 0",
            "f130 after f100 command USER_INVENTORY: live 4, added [\"256x256/21/9\"], removed 0",
        ]
    );
    assert_eq!(texture_changes(textures, session, 100).len(), 1);
    let line = |f: u32, p: u64, h: u64, s: u32| {
        format!(
            r#"{{"frame":{f},"rec":"mem","ws":1,"private":{},"held":{},"pipelines":{s},"textures":9,"texture_bytes":99}}"#,
            mib(p),
            mib(h)
        )
    };
    let memory = [
        line(300, 300, 1, 20),
        line(600, 304, 2, 22),
        line(900, 308, 3, 22),
    ]
    .join("\n");
    assert_eq!(
        split(&memory, 600).as_deref(),
        Some(
            "held 2.0 -> 3.0 MiB, slope 6.000 MiB a minute; private less held 302.0 -> 305.0 MiB, slope 18.000 MiB a minute; pipelines/textures/texture_bytes/live_textures/live_buffers/live_buffer_bytes/model_textures/model_texture_bytes 22/9/99/0/0/0/0/0 -> 22/9/99/0/0/0/0/0"
        )
    );
    assert_eq!(
        split(r#"{"frame":600,"rec":"mem","ws":5,"private":7}"#, 0),
        None
    );
    assert_eq!(
        dump_frame(
            "{\"frame\":12,\"rec\":\"dump\",\"label\":\"space\"}\n",
            "space"
        ),
        Some(12)
    );
}
