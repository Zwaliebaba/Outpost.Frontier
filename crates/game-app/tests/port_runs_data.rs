//! The port's own client against the C++ client on the oracle scripts of
//! `tests/fixtures/port_runs.txt` (P5.1, the port's `+oracle` beyond the
//! menu). Each line names a port run of the client-oracle job (the Rust
//! `OutpostFrontier.exe +oracle <script>`), the C++ run it is judged
//! against (the same script from the same starting user folder), the dump
//! that ends the session comparison and the dumps whose trees are compared.
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the job's output folder, which holds
//! both runs.
//!
//! - `session.jsonl`: the screen changes, the dumps, the waits and the
//!   script lines' results (`game_app::oracle::compare::exe_session_records`,
//!   the screenshots' names compared) up to and including the `until` dump.
//! - `tree.jsonl`: each listed dump's head and nodes, with the masks of the
//!   port's menu run (`compare::PORT_RUN`) and its bounded tolerances
//!   (`compare::PORT_RUN_TOLERANCES`, none at present); the port's
//!   dump is renumbered to the C++ one's, since a screen the port changes
//!   differently moves the numbers.
//! - the line's `streams` (`iclient.jsonl`, `audio.jsonl`): every record
//!   up to the frame of the `until` dump, inclusive (each run's own frame;
//!   the C++ one's when the port's run has no such dump), with the stream
//!   masks of `port_run_masks.txt`, each counted under its row.
//! - each listed dump's `cursor` and `button` records in `session.jsonl`
//!   (the software cursor and every button's state, `WriteButtons`).
//!
//! A comparison that judges nothing fails: each C++ run must have its
//! dumps and their nodes, and the list must name a run.
//!
//! `tests/fixtures/port_run_reports.txt` lists runs in the same format
//! whose comparison is printed and not judged: a play-test trace past a
//! run's judged dump (PT10's o1 in space), each difference then logged as
//! its own item. A dump the C++ run lacks is skipped there.
//!
//! `the_draws_of_rand_are_counted` prints, for each port run, two first
//! frames of the shared `rand()` (`rand.jsonl`, D1421), with the callers:
//! the one in which the clients draw a different number, where a missing
//! effect or decision shows, and the one in which a draw goes to another
//! caller, where an order changed (D852). It judges nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use game_app::oracle::compare;
use game_app::oracle::port_runs::{self, PortRun, PortRunMask, Stream, Verdict};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn lines(dir: &Path, file: &str) -> Vec<String> {
    let path = dir.join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(String::from)
        .collect()
}

/// The `dump` record labelled `label` in `session.jsonl`: its index and
/// its dump number.
fn labelled_dump(session: &[String], label: &str) -> Option<(usize, u32)> {
    let label = format!("\"label\":\"{label}\"");
    session.iter().enumerate().find_map(|(i, l)| {
        if !(l.contains("\"rec\":\"dump\"") && l.contains(&label)) {
            return None;
        }
        let rest = &l[l.find("\"dump\":")? + 7..];
        let end = rest.find(|c: char| !c.is_ascii_digit())?;
        Some((i, rest[..end].parse().ok()?))
    })
}

/// The tree lines of dump `dump`, renumbered to `to`.
fn dump_lines(tree: &[String], dump: u32, to: u32) -> Vec<String> {
    let from = format!("\"dump\":{dump},");
    let into = format!("\"dump\":{to},");
    tree.iter()
        .filter(|l| l.contains(&from))
        .map(|l| l.replacen(&from, &into, 1))
        .collect()
}

/// The `cursor` and `button` records of dump `dump` in `session.jsonl`,
/// from their `rec` on, without the dump's number.
fn button_lines(session: &[String], dump: u32) -> Vec<String> {
    let of_dump = format!("\"dump\":{dump},");
    session
        .iter()
        .filter(|l| {
            (l.contains("\"rec\":\"cursor\"") || l.contains("\"rec\":\"button\""))
                && l.contains(&of_dump)
        })
        .filter_map(|l| Some(format!("{{{}", &l[l.find("\"rec\":")?..]).replacen(&of_dump, "", 1)))
        .collect()
}

/// Dump `label`'s cursor and button records of the two runs, printed: how
/// many are equal, or each differing record of both. True when they are
/// equal and there are some.
fn report_buttons(label: &str, port: &[String], cpp: &[String]) -> bool {
    if cpp.is_empty() {
        println!("buttons {label}: the C++ run wrote no button records");
        return false;
    }
    if port == cpp {
        println!("buttons {label}: {} records equal", cpp.len());
        return true;
    }
    println!(
        "buttons {label}: {} port and {} C++ records; the differing ones:",
        port.len(),
        cpp.len()
    );
    for i in 0..port.len().max(cpp.len()) {
        let (p, c) = (port.get(i), cpp.get(i));
        if p != c {
            println!("    port: {}", p.map_or("-", String::as_str));
            println!("    C++:  {}", c.map_or("-", String::as_str));
        }
    }
    false
}

#[test]
fn a_buttons_other_state_makes_a_dump_differ() {
    let session = |state: u32| {
        [
            r#"{"frame":9,"rec":"dump","dump":2,"label":"space","tree":true}"#.to_owned(),
            r#"{"frame":9,"rec":"cursor","dump":2,"name":"arrow"}"#.to_owned(),
            format!(r#"{{"frame":9,"rec":"button","dump":2,"i":4,"name":"Close","bits":{state}}}"#),
            r#"{"frame":12,"rec":"button","dump":3,"i":4,"name":"Close","bits":9}"#.to_owned(),
        ]
    };
    let of = |state| button_lines(&session(state), 2);
    assert_eq!(of(0).len(), 2);
    assert!(report_buttons("space", &of(0), &of(0)));
    assert!(!report_buttons("space", &of(1), &of(0)));
    assert!(!report_buttons("space", &of(0), &[]));
}

/// The comparison of one file's records, printed with at most `shown`
/// differing records; true when equal.
fn report_up_to(file: &str, port: &compare::Masked, cpp: &compare::Masked, shown: usize) -> bool {
    println!(
        "{file} masks: port {}; C++ {}",
        port.summary(),
        cpp.summary()
    );
    let (port, cpp) = (&port.lines, &cpp.lines);
    assert!(
        !cpp.is_empty(),
        "{file}: the C++ run has no records to compare"
    );
    let equal = port.iter().zip(cpp).filter(|(a, b)| a == b).count();
    if port == cpp {
        println!("{file}: {equal} records equal");
        return true;
    }
    println!(
        "{file}: {equal} of {} records equal at the same place ({} in the port's run)",
        cpp.len(),
        port.len()
    );
    for (i, (a, b)) in port
        .iter()
        .zip(cpp)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .take(shown)
    {
        println!("  record {i}:\n    port: {a}\n    C++:  {b}");
    }
    if port.len() < cpp.len() {
        println!("  first C++ record the port lacks: {}", cpp[port.len()]);
    }
    false
}

/// Roots the port does not make yet, each named by its open temporary
/// divergence row: the C++ dump's root of that name and its subtree are
/// taken out before the comparison (and counted), the later nodes'
/// indices and the head's counts adjusted.
/// None now.
const ABSENT_ROOTS: &[(&str, &str)] = &[];

/// The number after `"<key>":` in a record.
fn field_int(line: &str, key: &str) -> Option<i64> {
    let at = line.find(&format!("\"{key}\":"))? + key.len() + 3;
    let rest = &line[at..];
    let end = rest
        .find(|c: char| c != '-' && !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// `line` with the number after `"<key>":` replaced.
fn set_field_int(line: &str, key: &str, value: i64) -> String {
    let Some(old) = field_int(line, key) else {
        return line.to_string();
    };
    line.replacen(
        &format!("\"{key}\":{old}"),
        &format!("\"{key}\":{value}"),
        1,
    )
}

/// A dump's lines (head first) without the roots of [`ABSENT_ROOTS`]:
/// the lines kept and the nodes taken out, per row.
fn without_absent_roots(lines: &[String]) -> (Vec<String>, Vec<(&'static str, usize)>) {
    let mut out: Vec<String> = Vec::new();
    let mut taken = Vec::new();
    let mut removed: Vec<(i64, i64)> = Vec::new(); // (first index, count)
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        let root = field_int(line, "d") == Some(0) && field_int(line, "p") == Some(-1);
        let absent = root
            .then(|| {
                ABSENT_ROOTS
                    .iter()
                    .find(|(_, name)| line.contains(&format!("\"name\":\"{name}\"")))
            })
            .flatten();
        if let Some((row, _)) = absent {
            let first = field_int(line, "i").unwrap_or(0);
            let mut end = i + 1;
            while end < lines.len() && field_int(&lines[end], "d").is_some_and(|d| d > 0) {
                end += 1;
            }
            let count = end - i;
            taken.push((*row, count));
            removed.push((first, i64::try_from(count).unwrap_or(0)));
            i = end;
            continue;
        }
        out.push(line.clone());
        i += 1;
    }
    if removed.is_empty() {
        return (out, taken);
    }
    let shift = |index: i64| -> i64 {
        index
            - removed
                .iter()
                .filter(|(first, _)| index > *first)
                .map(|(_, n)| n)
                .sum::<i64>()
    };
    let total: i64 = removed.iter().map(|(_, n)| n).sum();
    let roots = i64::try_from(removed.len()).unwrap_or(0);
    let out = out
        .into_iter()
        .map(|l| {
            if l.contains("\"rec\":\"dump\"") {
                let r = field_int(&l, "roots").unwrap_or(0);
                let n = field_int(&l, "nodes").unwrap_or(0);
                return set_field_int(&set_field_int(&l, "roots", r - roots), "nodes", n - total);
            }
            let l = match field_int(&l, "i") {
                Some(v) => set_field_int(&l, "i", shift(v)),
                None => l,
            };
            match field_int(&l, "p") {
                Some(v) if v >= 0 => set_field_int(&l, "p", shift(v)),
                _ => l,
            }
        })
        .collect();
    (out, taken)
}

/// The frame of a session record.
fn record_frame(line: &str) -> u32 {
    port_runs::record_frame(line).unwrap_or_else(|| panic!("a record without a frame: {line}"))
}

/// One stream of a port run against its C++ run, each up to its own
/// `until` frame; true when equal.
#[allow(clippy::too_many_arguments)]
fn compare_stream(
    port: &Path,
    cpp: &Path,
    run: &PortRun,
    stream: Stream,
    port_until: u32,
    cpp_until: u32,
    masks: &[PortRunMask],
    judged: bool,
) -> bool {
    let file = stream.file();
    let port_lines = if port.join(file).exists() {
        lines(port, file)
    } else {
        println!("{}: the port's run wrote no {file}", run.name);
        Vec::new()
    };
    let mut counts = Vec::new();
    let cpp_records = port_runs::stream_records(
        &lines(cpp, file),
        cpp_until,
        masks,
        &run.name,
        stream,
        &mut counts,
    );
    let mut port_counts = Vec::new();
    let port_records = port_runs::stream_records(
        &port_lines,
        port_until,
        masks,
        &run.name,
        stream,
        &mut port_counts,
    );
    for (row, n) in &counts {
        println!("{file}: {row}: {n} C++ values masked (port_run_masks.txt)");
    }
    for (row, n) in &port_counts {
        println!("{file}: {row}: {n} port values masked (port_run_masks.txt)");
    }
    let verdict = port_runs::judge(&port_records, &cpp_records);
    assert!(
        !judged || verdict != Verdict::NothingJudged,
        "{}: {file} has no records up to frame {cpp_until} to compare",
        run.cpp
    );
    // The report prints the records that differ; its answer is the verdict's.
    let wrapped = |lines: Vec<String>| compare::Masked {
        lines,
        ..compare::Masked::default()
    };
    let _ = report_up_to(
        &format!("{file} to frame {cpp_until}"),
        &wrapped(port_records),
        &wrapped(cpp_records),
        shown(judged),
    );
    verdict.passes()
}

/// The frame of the script's last `srand` line.
fn last_seed(session: &[String]) -> Option<u32> {
    let line = |l: &&String| {
        l.contains("\"rec\":\"script\"")
            && l.contains("\"text\":\"srand ")
            && l.contains("\"ok\":true")
    };
    session.iter().rfind(line).map(|l| record_frame(l))
}

/// The `iclient.jsonl` calls and the `shipview` records of the frames from
/// `from`, the script's last `srand`, to `until`: both clients draw the
/// same numbers again from there. Compared frame by frame, as the frames
/// before may have left more records in one of them, and the first two may
/// still hold the last calls of what went on there. Without [`RUNNING_ON`].
fn report_from_seed(port: &Path, cpp: &Path, from: u32, until: u32) {
    for (file, kind) in [
        ("iclient.jsonl", "\"m\":"),
        ("ai.jsonl", "\"rec\":\"shipview\""),
    ] {
        let frames = |dir: &Path| {
            let mut frames: BTreeMap<u32, Vec<String>> = BTreeMap::new();
            let all = if dir.join(file).exists() {
                lines(dir, file)
            } else {
                Vec::new()
            };
            for l in all.iter().filter(|l| l.contains(kind)) {
                let at = port_runs::record_frame(l).filter(|f| (from..=until).contains(f));
                if let Some(at) = at {
                    frames.entry(at).or_default().push(without_running_on(l));
                }
            }
            frames
        };
        let (port, cpp) = (frames(port), frames(cpp));
        if cpp.is_empty() {
            continue;
        }
        let none = Vec::new();
        let (mut both, mut order, mut alone) = (0, Vec::new(), Vec::new());
        let at: BTreeSet<u32> = port.keys().chain(cpp.keys()).copied().collect();
        for f in at {
            let port = port.get(&f).unwrap_or(&none);
            let mut left: Vec<&String> = cpp.get(&f).unwrap_or(&none).iter().collect();
            let before = alone.len();
            for l in port {
                if let Some(k) = left.iter().position(|c| *c == l) {
                    left.remove(k);
                    both += 1;
                } else {
                    alone.push(format!("port: {l}"));
                }
            }
            alone.extend(left.iter().map(|l| format!("C++:  {l}")));
            if alone.len() == before && cpp.get(&f) != Some(port) {
                order.push(f);
            }
        }
        println!(
            "{file} from the last srand, frame {from}, to frame {until}: {both} records in both; \
             {} in one of them; the same in another order in frames {order:?}",
            alone.len()
        );
        for l in alone.iter().take(shown(false)) {
            println!("    {l}");
        }
    }
}

/// Fields that go on from before the last `srand`: a call's count since the
/// start, and a body's core state with its environment's countdown and own
/// random number (`shipview`).
const RUNNING_ON: &[&str] = &["seq", "movement", "movement_check", "ivp_seed"];

/// A record without the integers of [`RUNNING_ON`].
fn without_running_on(line: &str) -> String {
    let mut line = line.to_owned();
    for key in RUNNING_ON {
        let key = format!(",\"{key}\":");
        if let Some(at) = line.find(&key) {
            let rest = &line[at + key.len()..];
            let end = rest.find([',', '}']).unwrap_or(rest.len());
            line = format!("{}{}", &line[..at], &rest[end..]);
        }
    }
    line
}

#[test]
fn the_records_after_the_last_srand_go_without_what_runs_on() {
    let session = [
        r#"{"frame":5,"rec":"script","line":3,"text":"srand 1","ok":true,"note":""}"#,
        r#"{"frame":9,"rec":"script","line":4,"text":"srand 1","ok":true,"note":""}"#,
        r#"{"frame":10,"rec":"script","line":5,"text":"srand","ok":false,"note":"usage"}"#,
    ]
    .map(str::to_owned);
    assert_eq!(last_seed(&session), Some(9));
    assert_eq!(last_seed(&session[2..]), None);
    assert_eq!(
        without_running_on(r#"{"frame":9,"seq":17,"slot":4,"m":"X","a":{}}"#),
        r#"{"frame":9,"slot":4,"m":"X","a":{}}"#
    );
    assert_eq!(
        without_running_on(
            r#"{"frame":9,"rec":"shipview","id":10,"strafe":0,"movement":-1,"movement_check":18,"ivp_seed":7}"#
        ),
        r#"{"frame":9,"rec":"shipview","id":10,"strafe":0}"#
    );
}

/// The differing records a comparison prints: 8 for a judged run, 64 for
/// a reported one (a play-test trace lists them all).
fn shown(judged: bool) -> usize {
    if judged { 8 } else { 64 }
}

/// One port run against its C++ run; true when every comparison is equal.
/// A reported run (`judged` false) skips a dump the C++ run lacks.
fn compare_run(root: &Path, run: &PortRun, masks: &[PortRunMask], judged: bool) -> bool {
    println!("== {} against {}", run.name, run.cpp);
    let (port, cpp) = (root.join(&run.name), root.join(&run.cpp));
    let cpp_session = lines(&cpp, "session.jsonl");
    let port_session = if port.join("session.jsonl").exists() {
        lines(&port, "session.jsonl")
    } else {
        println!("{}: the port's run wrote no session.jsonl", run.name);
        Vec::new()
    };
    let Some((cpp_at, _)) = labelled_dump(&cpp_session, &run.until) else {
        assert!(!judged, "{}: no dump labelled {}", run.cpp, run.until);
        println!("{}: no dump labelled {}; not reported", run.cpp, run.until);
        return false;
    };
    let port_upto =
        labelled_dump(&port_session, &run.until).map_or(port_session.len(), |(i, _)| i + 1);
    let mut equal = report_up_to(
        "session.jsonl",
        &compare::exe_session_records(&port_session[..port_upto]),
        &compare::exe_session_records(&cpp_session[..=cpp_at]),
        shown(judged),
    );
    let cpp_until = record_frame(&cpp_session[cpp_at]);
    let port_until = labelled_dump(&port_session, &run.until)
        .map_or(cpp_until, |(i, _)| record_frame(&port_session[i]));
    for stream in &run.streams {
        equal &= compare_stream(
            &port, &cpp, run, *stream, port_until, cpp_until, masks, judged,
        );
    }
    if !judged && let Some(from) = last_seed(&cpp_session) {
        report_from_seed(&port, &cpp, from, cpp_until);
    }
    let heights = std::env::var_os("OUTPOST_CLIENT_ORACLE_MASK_HEIGHTS").is_none();
    for label in &run.trees {
        let Some((_, cpp_dump)) = labelled_dump(&cpp_session, label) else {
            assert!(!judged, "{}: no dump labelled {label}", run.cpp);
            println!("tree.jsonl {label}: the C++ run has no such dump; skipped");
            continue;
        };
        let cpp_all = dump_lines(&lines(&cpp, "tree.jsonl"), cpp_dump, cpp_dump);
        let (cpp_lines, taken) = without_absent_roots(&cpp_all);
        for (row, count) in &taken {
            println!("tree.jsonl {label}: {row}: {count} C++ nodes of an absent root taken out");
        }
        assert!(
            cpp_lines.len() > 1,
            "{}: the {label} dump has no nodes",
            run.cpp
        );
        let port_lines = labelled_dump(&port_session, label).map_or_else(Vec::new, |(_, n)| {
            dump_lines(&lines(&port, "tree.jsonl"), n, cpp_dump)
        });
        let mut counts = Vec::new();
        let cpp_lines = port_runs::apply_masks(&cpp_lines, masks, &run.name, label, &mut counts);
        let mut port_counts = Vec::new();
        let port_lines =
            port_runs::apply_masks(&port_lines, masks, &run.name, label, &mut port_counts);
        for (row, n) in &counts {
            println!("tree.jsonl {label}: {row}: {n} C++ values masked (port_run_masks.txt)");
        }
        let cpp_tree = compare::exe_tree_records(&cpp_lines, heights, compare::PORT_RUN);
        let mut port_tree = compare::exe_tree_records(&port_lines, heights, compare::PORT_RUN);
        compare::tolerate(&mut port_tree, &cpp_tree, compare::PORT_RUN_TOLERANCES);
        equal &= report_up_to(
            &format!("tree.jsonl {label}"),
            &port_tree,
            &cpp_tree,
            shown(judged),
        );
        let port_buttons = labelled_dump(&port_session, label)
            .map_or_else(Vec::new, |(_, n)| button_lines(&port_session, n));
        equal &= report_buttons(label, &port_buttons, &button_lines(&cpp_session, cpp_dump));
    }
    equal
}

/// Whether the job ran the port run `name`: `OUTPOST_PORT_RUNS` names the
/// runs a branch's job runs (the client-oracle workflow), and unset or empty
/// means every run of `port_runs.txt`.
fn selected(name: &str) -> bool {
    let only = std::env::var("OUTPOST_PORT_RUNS").unwrap_or_default();
    let ran =
        only.split_whitespace().next().is_none() || only.split_whitespace().any(|n| n == name);
    if !ran {
        println!("{name}: not run on this branch (OUTPOST_PORT_RUNS); not compared");
    }
    ran
}

#[test]
fn the_port_runs_equal_the_cpp_clients() {
    let runs = port_runs::parse_runs(&fixture("port_runs.txt"));
    let masks = port_runs::parse_masks(&fixture("port_run_masks.txt"));
    assert!(!runs.is_empty(), "port_runs.txt names no run");
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    let differing: Vec<&str> = runs
        .iter()
        .filter(|run| selected(&run.name))
        .filter(|run| !compare_run(&root, run, &masks, true))
        .map(|run| run.name.as_str())
        .collect();
    assert!(
        differing.is_empty(),
        "port runs differing from the C++ client's: {differing:?}"
    );
}

/// PT95: the talks of the bar's characters (run bk1) stand the player and
/// put the cameras where the room has them for each character: every
/// `gfspawn` record of a `Special/` marker or `Camera/` camera equal to the
/// C++ client's, in order.
#[test]
fn the_bars_talks_use_the_rooms_marks_and_cameras() {
    const RUN: (&str, &str) = ("port-bk1", "bk1");
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    if !selected(RUN.0) {
        return;
    }
    let spawns = |run: &str| -> Vec<String> {
        lines(&root.join(run), "layout.jsonl")
            .into_iter()
            .filter(|l| l.contains("\"rec\":\"gfspawn\""))
            .filter(|l| {
                let name = json_field(l, "name").to_ascii_lowercase();
                let name = name.trim_start_matches('"');
                name.starts_with("special/") || name.starts_with("camera/")
            })
            .collect()
    };
    let (port, cpp) = (spawns(RUN.0), spawns(RUN.1));
    println!(
        "{} marks and cameras of the bar's talks in the C++ run, {} in the port's",
        cpp.len(),
        port.len()
    );
    assert!(cpp.len() > 100, "the C++ run's talks: {}", cpp.len());
    let differing: Vec<_> = port.iter().zip(&cpp).filter(|(p, c)| p != c).collect();
    for (port, cpp) in differing.iter().take(8) {
        println!("  port {port}\n  C++  {cpp}");
    }
    assert!(
        differing.is_empty() && port.len() == cpp.len(),
        "{} of {} differ",
        differing.len(),
        cpp.len()
    );
}

/// P6.3: the player walks as in the C++ client (run wr1). At each of the
/// script's `charpos` lines, before the walk, standing, after a second's
/// walk and a second's run, after half a second aslant, stopped, and given
/// back, the player's root bone is where the C++ client's is and faces the
/// same way.
#[test]
fn the_player_walks_as_in_the_cpp_client() {
    const RUN: (&str, &str) = ("port-wr1", "wr1");
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    if !selected(RUN.0) {
        return;
    }
    let floats = |line: &str, name: &str| -> Vec<f32> {
        json_field(line, name)
            .trim_matches(['[', ']'])
            .split(',')
            .filter_map(|w| u32::from_str_radix(w.trim_matches('"'), 16).ok())
            .map(f32::from_bits)
            .collect()
    };
    // The player's: its idle script is the pc's fidget.
    let player = |run: &str| -> Vec<Vec<f32>> {
        lines(&root.join(run), "layout.jsonl")
            .iter()
            .filter(|l| l.contains("\"rec\":\"charpos\"") && l.contains("player_fidget"))
            .map(|l| [floats(l, "pos"), floats(l, "orient")].concat())
            .collect()
    };
    let (port, cpp) = (player(RUN.0), player(RUN.1));
    for (at, (port, cpp)) in port.iter().zip(&cpp).enumerate() {
        println!("{at}: port {:?}\n   C++  {:?}", &port[..3], &cpp[..3]);
    }
    assert_eq!(
        (port.len(), cpp.len()),
        (7, 7),
        "the script's charpos lines"
    );
    let gone = |from: usize, to: usize| {
        let d = |i: usize| cpp[to][i] - cpp[from][i];
        d(0).hypot(d(2))
    };
    assert!((gone(1, 2) - 1.65).abs() < 0.1, "the C++ client walked");
    assert!((gone(2, 3) - 4.2).abs() < 0.2, "and ran");
    for (at, (port, cpp)) in port.iter().zip(&cpp).enumerate() {
        assert_eq!(port.len(), 12);
        for (port, cpp) in port.iter().zip(cpp) {
            assert!((port - cpp).abs() < 1e-3, "charpos {at}: {port} for {cpp}");
        }
    }
}

/// D1430: the opening's cityscape scene (run mp1) lets an extra and the
/// player's character go in one frame, and their own scripts restart in the
/// order the characters were made: every `gfspawn` record after the base's
/// entry equal to the C++ client's, in order.
#[test]
fn a_scenes_characters_restart_in_the_cpp_clients_order() {
    const RUN: (&str, &str) = ("port-mp1", "mp1");
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    if !selected(RUN.0) {
        return;
    }
    let spawns = |run: &str| -> Vec<String> {
        let all: Vec<String> = lines(&root.join(run), "layout.jsonl")
            .into_iter()
            .filter(|l| l.contains("\"rec\":\"gfspawn\""))
            .collect();
        let frame = |l: &str| json_field(l, "frame").parse::<u32>().unwrap_or(0);
        // The menu's scene, then the base's entry in one frame.
        let entry = all.iter().map(|l| frame(l)).find(|&f| f > 0);
        all.into_iter().filter(|l| Some(frame(l)) > entry).collect()
    };
    let (port, cpp) = (spawns(RUN.0), spawns(RUN.1));
    println!("{} spawns after the base's entry in the C++ run", cpp.len());
    assert!(cpp.len() >= 5, "the C++ run's restarts: {cpp:?}");
    assert_eq!(port, cpp);
}

/// D1724: a field's billboards take the ambient and the fog of the nebula
/// at the field's zone. In fc06's Reppu field (run neb4) that nebula has
/// fog: each `bblight` record of the three space dumps has the C++ client's
/// zone, fog colour and fog range, and in the first its colours but for
/// last bits (the C++ client draws in 24-bit precision). The colours go by
/// the camera's view. Ships attack the player in both clients and turn it,
/// but their shots part from f201 on (two draws in another order, D852), so
/// the later dumps' colours are printed only.
#[test]
fn a_fields_billboards_have_the_cpp_clients_light_and_fog() {
    const RUN: (&str, &str) = ("port-neb4", "neb4");
    /// Units in the last place: 6 at most in o1c's 84 records (run
    /// 51150055164).
    const LAST_BITS: u32 = 8;
    /// A colour near black is the rest of a sum that cancels, so its last
    /// bits weigh more: a hundredth of one step of the 8-bit colour drawn.
    const NEAR_BLACK: f32 = 4e-5;
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    if !selected(RUN.0) {
        return;
    }
    let bits = |l: &str, name: &str| -> Vec<u32> {
        json_field(l, name)
            .split('"')
            .filter_map(|w| u32::from_str_radix(w, 16).ok())
            .collect()
    };
    let mut fogged = 0;
    let mut differing = Vec::new();
    for (label, same_view) in [
        // The dump of the space screen's entry, f220.
        ("client-2", true),
        ("space", false),
        ("space-later", false),
    ] {
        let of = |run: &str| -> Vec<String> {
            scene_records(&root.join(run), label)
                .unwrap_or_else(|| panic!("{run}: no scene dump {label}"))
                .into_iter()
                .filter(|l| l.contains(r#""rec":"bblight""#))
                .collect()
        };
        let (port, cpp) = (of(RUN.0), of(RUN.1));
        println!("{label}: {} records in the C++ run", cpp.len());
        assert_eq!(
            port.len(),
            cpp.len(),
            "{label}: the port's {port:?}\n{cpp:?}"
        );
        for (p, c) in port.iter().zip(&cpp) {
            println!("  port {p}\n  C++  {c}");
            fogged += usize::from(json_field(c, "fog") != "null");
            let same = ["zone", "lit", "fog", "color", "range"]
                .iter()
                .all(|name| json_field(p, name) == json_field(c, name));
            let near = ["center", "corner0", "corner1", "corner2", "corner3"]
                .iter()
                .all(|name| {
                    let (a, b) = (bits(p, name), bits(c, name));
                    a.len() == 3
                        && b.len() == 3
                        && a.iter().zip(&b).all(|(&a, &b)| {
                            a.abs_diff(b) <= LAST_BITS
                                || (f32::from_bits(a) - f32::from_bits(b)).abs() <= NEAR_BLACK
                        })
                });
            if !near {
                println!("  the colours differ");
            }
            if !same || (same_view && !near) {
                differing.push(label);
            }
        }
    }
    assert!(fogged > 0, "no field with fog in the C++ run");
    assert!(differing.is_empty(), "records differ in {differing:?}");
}

/// The reported runs (`port_run_reports.txt`): each compared and printed,
/// never judged.
#[test]
fn the_reported_runs_are_printed() {
    let runs = port_runs::parse_runs(&fixture("port_run_reports.txt"));
    let masks = port_runs::parse_masks(&fixture("port_run_masks.txt"));
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was reported");
        return;
    };
    for run in runs.iter().filter(|run| selected(&run.name)) {
        if !root.join(&run.name).exists() {
            println!("{}: no port run output; not reported", run.name);
            continue;
        }
        println!("(reported, not judged)");
        let equal = compare_run(&root, run, &masks, false);
        println!(
            "{}: reported {}",
            run.name,
            if equal { "equal" } else { "with differences" }
        );
    }
}

/// Gate G5.1's P5.11 screens (`screen_inventory.rs`): each screen, the
/// port run that judges it and the compared dumps of that run at least one
/// of which holds it in the C++ client's tree (a node of that class or
/// name, at any depth). The icon's flights last 0.2 s out of the button
/// and 0.3 s into it, so their dumps are three frames apart: into it as
/// mb1's banner goes, out of it as mp1's next objective's banner opens
/// (mb1's banner opens without it: the arrival caption keeps the story
/// star's idle time short).
const JUDGED_SCREENS: &[(&str, &str, &[&str])] = &[
    // The next objective's banner, which the pop-up's close opens (mp1, from
    // Mission_01a's start save). t1's `client-2` and mb1's banner dumps
    // start from the save chain that o1 changes, and in run 47484905228
    // neither holds the banner.
    (
        "MissionObjectiveWindow",
        "port-mp1",
        &["closed-3", "closed-6", "closed-9", "closed-120"],
    ),
    (
        "MissionLogMoveFromNNWindow",
        "port-mp1",
        &["closed-3", "closed-6"],
    ),
    (
        "MissionLogMoveToNNWindow",
        "port-mp1",
        // The banner the pop-up's close opens lasts about four seconds,
        // then the icon flies back into the mission-log button.
        &[
            "closed-123",
            "closed-126",
            "closed-129",
            "closed-132",
            "closed-135",
            "closed-138",
            "closed-141",
            "closed-144",
            "closed-147",
            "closed-150",
        ],
    ),
    ("NeuroNetMissionMessage", "port-mp1", &["popup-3179"]),
    (
        "NN_OfferDialog",
        "port-o1",
        &[
            "offer-300",
            "offer-600",
            "offer-900",
            "offer-1200",
            "offer-1500",
            "offer-1800",
            "offer-2100",
            "offer-2400",
            "offer",
        ],
    ),
];

/// [`JUDGED_SCREENS`]: each run is listed and compares the named dumps;
/// with the job's output, one of those dumps of the C++ run holds the
/// screen, so the port run's tree comparison judges it.
#[test]
fn the_p511_screens_are_judged_by_a_compared_dump() {
    let runs = port_runs::parse_runs(&fixture("port_runs.txt"));
    for (screen, name, dumps) in JUDGED_SCREENS {
        let run = runs
            .iter()
            .find(|r| r.name == *name)
            .unwrap_or_else(|| panic!("{screen}: port_runs.txt has no run {name}"));
        for dump in *dumps {
            assert!(
                run.trees.iter().any(|t| t == dump),
                "{screen}: {name} does not compare the dump {dump}"
            );
        }
    }
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; no tree was read");
        return;
    };
    for (screen, name, dumps) in JUDGED_SCREENS {
        let run = runs.iter().find(|r| r.name == *name).expect("listed");
        let cpp = root.join(&run.cpp);
        let session = lines(&cpp, "session.jsonl");
        let tree = lines(&cpp, "tree.jsonl");
        let class = format!("\"class\":\"{screen}\"");
        let named = format!("\"name\":\"{screen}\"");
        let holding: Vec<&str> = dumps
            .iter()
            .copied()
            .filter(|dump| {
                labelled_dump(&session, dump).is_some_and(|(_, n)| {
                    dump_lines(&tree, n, n)
                        .iter()
                        .any(|l| l.contains(&class) || l.contains(&named))
                })
            })
            .collect();
        println!(
            "{screen}: {} of {name}'s dumps {dumps:?} hold it: {holding:?}",
            run.cpp
        );
        assert!(
            !holding.is_empty(),
            "{screen}: no dump of {} among {dumps:?} holds it",
            run.cpp
        );
    }
}

/// One field of a JSON record line: an array in full, else up to the
/// next comma or brace; empty when the line has no such field.
fn json_field(line: &str, name: &str) -> String {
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
}

/// The records of `layout.jsonl`'s `scenedump` labelled `label` (the
/// `scene` command's head, then the records it counts); none when the
/// run has no such dump.
fn scene_records(dir: &Path, label: &str) -> Option<Vec<String>> {
    let text = fs::read_to_string(dir.join("layout.jsonl")).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let named = format!(r#""label":"{label}","#);
    let at = lines
        .iter()
        .position(|l| l.contains(r#""rec":"scenedump","#) && l.contains(&named))?;
    let count: usize = json_field(lines[at], "records").parse().ok()?;
    Some(
        lines[at + 1..lines.len().min(at + 1 + count)]
            .iter()
            .map(|l| (*l).to_owned())
            .collect(),
    )
}

/// PT9 (reopened 2026-12-07): the owner's view after the briefing's
/// Continue, at the owner's options (la1, `mission_launch.txt`, whose
/// transition scripts play M01A's opening cutscene). For each sampled
/// `scene` dump of both clients, the space camera's position and every
/// object the draw looked at (id, kind, position, whether it was
/// queued), so a player parked at `start_init`'s (5000, -5000, -25000)
/// or a missing formation shows directly. A report, not judged; a run
/// without the records prints that it has none.
#[test]
fn the_owners_opening_scenes_are_printed() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; no opening scenes are reported");
        return;
    };
    if !selected("port-la1") {
        return;
    }
    let mut labels = vec!["space-0".to_owned(), "space-90".to_owned()];
    labels.extend((300..=2100).step_by(300).map(|f| format!("space-{f}")));
    for label in &labels {
        println!("PT9 {label} (port-la1 / la1):");
        for (side, run) in [("C++ ", "la1"), ("port", "port-la1")] {
            let Some(recs) = scene_records(&root.join(run), label) else {
                println!("  {side}: no scene records");
                continue;
            };
            for l in recs.iter().filter(|l| l.contains(r#""rec":"spacecam""#)) {
                println!("  {side} camera pos {}", json_field(l, "pos"));
            }
            for l in recs.iter().filter(|l| l.contains(r#""rec":"spaceobj""#)) {
                println!(
                    "  {side} object {} kind {} pos {} dist {} queued {}",
                    json_field(l, "id"),
                    json_field(l, "kind"),
                    json_field(l, "pos"),
                    json_field(l, "dist"),
                    json_field(l, "queued")
                );
            }
        }
    }
}

/// PT34: m01a_rev2_04.thn's shot in o1's opening (requested at f11966 on
/// object 28, until _05 at f12136), where the C++ client's space camera
/// goes about 7,500 units from the port's. For the `scene` dumps inside it,
/// both clients' camera and object 28 (the shot's subject), so the
/// difference shows as the ship's place or the script's offset from it. A
/// report, not judged; a run without the records prints that it has none.
#[test]
fn the_opening_shot_on_object_28_is_printed() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; PT34's scenes are not reported");
        return;
    };
    if !selected("port-o1") {
        return;
    }
    for label in ["pt34-11970", "pt34-12100"] {
        println!("PT34 {label} (port-o1 / o1):");
        for (side, run) in [("C++ ", "o1"), ("port", "port-o1")] {
            let Some(recs) = scene_records(&root.join(run), label) else {
                println!("  {side}: no scene records");
                continue;
            };
            for l in recs.iter().filter(|l| l.contains(r#""rec":"spacecam""#)) {
                println!(
                    "  {side} camera pos {} orient {}",
                    json_field(l, "pos"),
                    json_field(l, "orient")
                );
            }
            let subject = recs
                .iter()
                .find(|l| l.contains(r#""rec":"spaceobj""#) && json_field(l, "id") == "28");
            match subject {
                Some(l) => println!(
                    "  {side} object 28 pos {} orient {} dist {} queued {}",
                    json_field(l, "pos"),
                    json_field(l, "orient"),
                    json_field(l, "dist"),
                    json_field(l, "queued")
                ),
                None => println!("  {side} object 28 not looked at"),
            }
        }
    }
}

/// The callers of `rand()` as numbers, one list for all runs and both
/// sides.
#[derive(Default)]
struct Callers {
    numbers: BTreeMap<String, u32>,
    names: Vec<String>,
}

/// The callers of each frame's draws, in order.
type Draws = BTreeMap<u32, Vec<u32>>;

impl Callers {
    /// A `rand.jsonl`'s draws. A caller is the port's place in the source,
    /// or the C++'s module and address with its function's name.
    fn read<'l>(&mut self, lines: impl Iterator<Item = &'l str>) -> Draws {
        let mut frames = Draws::new();
        let text = |line: &str, name: &str| json_field(line, name).trim_matches('"').to_owned();
        for line in lines.filter(|l| l.contains("\"rec\":\"rand\"")) {
            let at = text(line, "at").replace("\\\\", "/");
            let caller = if at.is_empty() {
                let rva = field_int(line, "rva").unwrap_or_default();
                format!("{} [{}+{rva}]", text(line, "fn"), text(line, "mod"))
            } else {
                at
            };
            let next = self.names.len() as u32;
            let number = *self.numbers.entry(caller.clone()).or_insert(next);
            if number == next {
                self.names.push(caller);
            }
            frames.entry(record_frame(line)).or_default().push(number);
        }
        frames
    }

    /// `draws` with each caller's number of times, in the order they first
    /// come.
    fn tally(&self, draws: &[u32]) -> String {
        let mut seen: Vec<(u32, usize)> = Vec::new();
        for &d in draws {
            match seen.iter_mut().find(|(n, _)| *n == d) {
                Some((_, count)) => *count += 1,
                None => seen.push((d, 1)),
            }
        }
        let parts: Vec<String> = seen
            .iter()
            .map(|&(n, c)| format!("{c}x {}", self.names[n as usize]))
            .collect();
        parts.join("; ")
    }
}

/// The frames up to the shorter run's last.
fn shared_frames(port: &Draws, cpp: &Draws) -> std::ops::Range<u32> {
    let end = |d: &Draws| d.keys().last().map_or(0, |f| f + 1);
    0..end(port).min(end(cpp))
}

fn draws_in(side: &Draws, frame: u32) -> &[u32] {
    side.get(&frame).map_or(&[], Vec::as_slice)
}

/// The first frame in which the two sides' counts differ, and how many do.
fn first_other_count(port: &Draws, cpp: &Draws) -> Option<(u32, usize)> {
    let mut other =
        shared_frames(port, cpp).filter(|&f| draws_in(port, f).len() != draws_in(cpp, f).len());
    let first = other.next()?;
    Some((first, 1 + other.count()))
}

/// How often each caller of the one side draws the same number as each of
/// the other's, over the frames with equal counts.
#[derive(Default)]
struct Partners(BTreeMap<u32, BTreeMap<u32, u32>>);

impl Partners {
    fn meet(&mut self, port: &Draws, cpp: &Draws) {
        for f in shared_frames(port, cpp) {
            let (p, c) = (draws_in(port, f), draws_in(cpp, f));
            if p.len() == c.len() {
                for (&p, &c) in p.iter().zip(c) {
                    *self.0.entry(p).or_default().entry(c).or_default() += 1;
                    *self.0.entry(c).or_default().entry(p).or_default() += 1;
                }
            }
        }
    }

    /// Whether `caller` meets `other` less than a fifth as often as the one
    /// it meets most.
    fn seldom(&self, caller: u32, other: u32) -> bool {
        let met = &self.0[&caller];
        5 * met.get(&other).copied().unwrap_or(0) < met.values().copied().max().unwrap_or(0)
    }

    /// The first frame with equal counts in which a draw goes to another
    /// caller, and the draw's place in it: both callers there usually meet
    /// someone else. One place of the C++ may be several of the port and the
    /// other way round, so a caller that usually meets the other is no
    /// change; a swap between two such places is therefore missed.
    fn first_other_caller(&self, port: &Draws, cpp: &Draws) -> Option<(u32, usize)> {
        shared_frames(port, cpp).find_map(|f| {
            let (p, c) = (draws_in(port, f), draws_in(cpp, f));
            // Only a frame with equal counts has made its callers partners.
            if p.len() != c.len() {
                return None;
            }
            let other = |(&p, &c): (&u32, &u32)| self.seldom(p, c) && self.seldom(c, p);
            Some((f, p.iter().zip(c).position(other)?))
        })
    }
}

#[test]
fn a_frame_with_other_draws_is_found() {
    let port = |frame: u32, line: u32| {
        format!(
            r#"{{"frame":{frame},"rec":"rand","i":0,"v":41,"at":"crates\\game-sim\\src\\a.rs:{line}","linked":true}}"#
        )
    };
    let cpp = |frame: u32, rva: u32| {
        format!(
            r#"{{"frame":{frame},"rec":"rand","i":0,"v":41,"mod":"Common.dll","rva":{rva},"fn":"F","off":2}}"#
        )
    };
    let mut callers = Callers::default();
    let mut read = |side: &dyn Fn(u32, u32) -> String, draws: &[(u32, u32)]| {
        let lines: Vec<String> = draws.iter().map(|&(f, at)| side(f, at)).collect();
        callers.read(lines.iter().map(String::as_str))
    };
    // Lines 1, 2 and 3 are the addresses 10, 20 and 30.
    let mut usual: Vec<(u32, u32)> = (0..10).flat_map(|f| [(f, 1), (f, 2), (f, 3)]).collect();
    let mut cpp_draws: Vec<(u32, u32)> = usual.iter().map(|&(f, n)| (f, 10 * n)).collect();
    // f10: the last two in the other order. f11: one more in the C++. f12:
    // the port alone.
    usual.extend([(10, 1), (10, 2), (10, 3), (11, 1), (12, 1)]);
    cpp_draws.extend([(10, 10), (10, 30), (10, 20), (11, 10), (11, 30), (11, 30)]);
    let port = read(&port, &usual);
    let cpp = read(&cpp, &cpp_draws);
    let mut partners = Partners::default();
    partners.meet(&port, &cpp);
    assert_eq!(first_other_count(&port, &cpp), Some((11, 1)), "to f11 only");
    assert_eq!(partners.first_other_caller(&port, &cpp), Some((10, 1)));
    assert_eq!(callers.tally(&port[&11]), "1x crates/game-sim/src/a.rs:1");
    assert_eq!(
        callers.tally(&cpp[&11]),
        "1x F [Common.dll+10]; 2x F [Common.dll+30]"
    );
    assert_eq!(first_other_count(&port, &port), None);
    // A caller only in frames with other counts has no partner.
    let (alone, one) = (Draws::from([(0, vec![7, 8])]), Draws::from([(0, vec![9])]));
    assert_eq!(partners.first_other_caller(&alone, &one), None);
}

/// The landings (`SendServerLand`) of an `iclient.jsonl`: `f<frame>` and
/// the ship's id.
fn landings(text: &str) -> Vec<String> {
    let lands = text
        .lines()
        .filter(|l| l.contains(r#""m":"SendServerLand""#));
    lands
        .map(|l| {
            let info = json_field(l, "Info");
            let id = info.trim_matches('"').get(..8).unwrap_or_default();
            let id = u32::from_str_radix(id, 16).map_or(0, u32::swap_bytes);
            format!("f{} ship {id}", json_field(l, "frame"))
        })
        .collect()
}

#[test]
fn a_landing_is_read_with_its_frame_and_ship() {
    let line = r#"{"frame":556,"seq":9,"slot":59,"m":"SendServerLand","a":{"ClientId":1,"Info":"2a0100000200000003000000"}}"#;
    let other = r#"{"frame":557,"seq":10,"slot":4,"m":"SendCommonSetTarget","a":{"ClientId":1,"Info":"19000000320000002500000000000000"}}"#;
    assert_eq!(landings(&format!("{other}\n{line}\n")), ["f556 ship 298"]);
}

/// The landings of each port run and of its C++ run: printed, never judged
/// (whether a dock's doors stand at another angle in a shot because the ship
/// landed in another frame).
#[test]
fn the_landings_of_both_clients_are_listed() {
    let runs = port_runs::parse_runs(&fixture("port_runs.txt"));
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; no landing was listed");
        return;
    };
    println!("(reported, not judged)");
    for run in runs.iter().filter(|run| selected(&run.name)) {
        let read = |name: &str| {
            let text = fs::read_to_string(root.join(name).join("iclient.jsonl"));
            text.map(|t| landings(&t)).unwrap_or_default()
        };
        let (port, cpp) = (read(&run.name), read(&run.cpp));
        if !port.is_empty() || !cpp.is_empty() {
            println!("{}: landings: port {port:?}, C++ {cpp:?}", run.name);
        }
    }
}

/// Each port run's draws of the shared `rand()` against its C++ run's,
/// frame by frame: printed, never judged.
#[test]
fn the_draws_of_rand_are_counted() {
    let runs = port_runs::parse_runs(&fixture("port_runs.txt"));
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was counted");
        return;
    };
    println!("(reported, not judged)");
    let mut callers = Callers::default();
    let mut partners = Partners::default();
    let mut read = Vec::new();
    for run in runs.iter().filter(|run| selected(&run.name)) {
        let text = |name: &str| fs::read_to_string(root.join(name).join("rand.jsonl")).ok();
        let (Some(port), Some(cpp)) = (text(&run.name), text(&run.cpp)) else {
            println!("{}: draws: no rand.jsonl on both sides", run.name);
            continue;
        };
        let (port, cpp) = (callers.read(port.lines()), callers.read(cpp.lines()));
        partners.meet(&port, &cpp);
        read.push((run.name.as_str(), port, cpp));
    }
    for (name, port, cpp) in &read {
        match first_other_count(port, cpp) {
            None => println!("{name}: draws: the same number in every frame"),
            Some((frame, others)) => {
                println!(
                    "{name}: draws: f{frame} is the first of {others} frames with another number"
                );
                for (side, draws) in [("port", port), ("C++ ", cpp)] {
                    let draws = draws_in(draws, frame);
                    println!("  {side} {}: {}", draws.len(), callers.tally(draws));
                }
            }
        }
        if let Some((frame, at)) = partners.first_other_caller(port, cpp) {
            let caller = |side: &Draws| &callers.names[draws_in(side, frame)[at] as usize];
            println!(
                "{name}: draws: f{frame} is the first with another caller (draw {at}): port {}, C++ {}",
                caller(port),
                caller(cpp)
            );
        }
    }
}
